import SwiftUI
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
        XCTAssertEqual(
            doc.applyReplaceAll(
                text: replaced.text,
                exceptions: replaced.exceptions,
                expectedRevision: startRevision
            ),
            .applied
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
        XCTAssertEqual(
            doc.applyReplaceAll(
                text: "stale replace\n",
                exceptions: [],
                expectedRevision: staleRevision
            ),
            .staleRevision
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
        XCTAssertEqual(
            doc.applyLineTransform(
                text: transformed.text,
                exceptions: transformed.exceptions,
                expectedRevision: rev
            ),
            .applied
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
    func testSafeSaveCreatesEmptyFileOverwritesAndRejectsExternalReplacement() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("bound.txt")
        // Match New Text File before exercising the editor's bound overwrite.
        _ = try TesseraCoreBridge.writeBound(
            url: fileURL, binding: nil, text: "", encoding: "UTF-8", eol: "LF"
        )
        XCTAssertEqual(try Data(contentsOf: fileURL), Data())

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

        XCTAssertTrue(doc.allowLossySaveOnce(for: doc.model.version))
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
        XCTAssertFalse(TesseraCoreBridge.supportedEncodings.contains("UTF-16 LE No BOM"))
        XCTAssertFalse(TesseraCoreBridge.supportedEncodings.contains("UTF-16 BE No BOM"))
        let custom = TesseraCoreBridge.formatPickerEncodings(including: "cp932")
        XCTAssertTrue(custom.contains("cp932"))
        XCTAssertEqual(
            TesseraCoreBridge.formatPickerEncodings(including: "Windows-1252").count,
            TesseraCoreBridge.supportedEncodings.count
        )
    }

    @MainActor
    func testReloadRefreshesCachedModelAndBlocksStaleOverwrite() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("reload.txt")
        try Data("first\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        await Task.yield()
        XCTAssertEqual(doc.model.text, "first\n")

        try Data("reloaded\n".utf8).write(to: fileURL)
        try doc.read(from: fileURL)
        // Before the dispatched main-actor sync finishes, stale generation must refuse mutating state.
        XCTAssertFalse(doc.updateText("stale overwrite\n"))
        XCTAssertEqual(doc.model.text, "reloaded\n")
    }

    @MainActor
    func testAdjacentMixedBreaksExactRangeDeletion() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("adjacent-eol.txt")
        try Data("a\n\rb".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertEqual(doc.model.text, "a\n\nb")
        XCTAssertEqual(doc.model.eol, "LF")

        XCTAssertTrue(doc.applyUtf16Edit(location: 1, length: 1, replacement: ""))
        XCTAssertEqual(doc.model.text, "a\nb")
        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("a\rb".utf8))
    }

    @MainActor
    func testPastedCrlfIsNormalizedWithoutRawCrEnteringModel() throws {
        let doc = TesseraBoundDocument(fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("paste.txt"))
        doc.applyDecoded(DecodedDocument(
            text: "a\nb",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        XCTAssertTrue(doc.applyUtf16Edit(location: 1, length: 1, replacement: "x\r\ny\rz", preserveBreaks: true))
        XCTAssertEqual(doc.model.text, "ax\ny\nzb")
        XCTAssertFalse(doc.model.text.containsCarriageReturnCodeUnit)

        // CRLF-only paste (no lone CR) must be caught via code-unit detection in both paths.
        XCTAssertTrue(doc.applyUtf16Edit(location: 0, length: 0, replacement: "p\r\nq", preserveBreaks: true))
        XCTAssertFalse(doc.model.text.containsCarriageReturnCodeUnit)

        XCTAssertTrue(doc.updateText("a\r\nb"))
        XCTAssertEqual(doc.model.text, "a\nb")
        XCTAssertFalse(doc.model.text.containsCarriageReturnCodeUnit)

        XCTAssertTrue(doc.updateText("one\r\ntwo\rthree"))
        XCTAssertEqual(doc.model.text, "one\ntwo\nthree")
        XCTAssertFalse(doc.model.text.containsCarriageReturnCodeUnit)
    }

    @MainActor
    func testKeyboardReturnFollowsDocumentEolWithoutCreatingLfException() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("crlf.txt")
        try Data("a\r\nb".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertEqual(doc.model.eol, "CRLF")
        XCTAssertTrue(doc.model.exceptions.isEmpty)

        XCTAssertTrue(doc.applyUtf16Edit(location: 2, length: 0, replacement: "\n", preserveBreaks: false))
        XCTAssertTrue(doc.model.exceptions.isEmpty)
        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("a\r\n\r\nb".utf8))
    }

    @MainActor
    func testStaleSavePayloadAndPreReloadGenerationAreRejectedAfterReload() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("save-gen.txt")
        try Data("v1\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        let staleGen = doc.model.syncedLoadGeneration
        XCTAssertTrue(doc.updateText("v1-dirty\n"))
        let stalePayload = try doc.contents(forType: "public.plain-text")

        try Data("v2-external\n".utf8).write(to: fileURL)
        try doc.read(from: fileURL)

        XCTAssertThrowsError(
            try doc.writeContents(stalePayload, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        )
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("v2-external\n".utf8))
        XCTAssertFalse(doc.updateText("stale-ime\n", expectedLoadGeneration: staleGen))
        XCTAssertEqual(doc.model.text, "v2-external\n")
    }

    @MainActor
    func testNormalizationCodeUnitCheckDistinguishesPrecomposedAndDecomposedUnicode() throws {
        let doc = TesseraBoundDocument(fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("norm.txt"))
        doc.applyDecoded(DecodedDocument(
            text: "é",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        let nfd = "e\u{0301}"
        XCTAssertEqual(doc.model.text, nfd)
        XCTAssertFalse(doc.model.text.utf8.elementsEqual(nfd.utf8))
        XCTAssertTrue(doc.updateText(nfd))
        XCTAssertTrue(doc.model.text.utf8.elementsEqual(nfd.utf8))
    }

    @MainActor
    func testNoOpReplaceAllReturnsUnchangedAndClosingRejectsEdits() throws {
        let doc = TesseraBoundDocument(fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("noop.txt"))
        doc.applyDecoded(DecodedDocument(
            text: "alpha\n",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        let rev = doc.model.revision
        let result = try TesseraCoreBridge.regexReplaceAll(
            text: doc.model.text,
            pattern: "alpha",
            replacement: "$0",
            matchCase: true,
            dotMatchesNewline: false,
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertEqual(result.count, 1)
        XCTAssertEqual(
            doc.applyReplaceAll(text: result.text, exceptions: result.exceptions, expectedRevision: rev),
            .unchanged
        )

        doc.model.isClosing = true
        XCTAssertFalse(doc.updateText("blocked\n"))
        XCTAssertFalse(doc.applyUtf16Edit(location: 0, length: 1, replacement: "X"))
        XCTAssertFalse(doc.updateEncoding("Windows-1252"))
        XCTAssertEqual(
            doc.applyReplaceAll(text: "blocked\n", exceptions: [], expectedRevision: rev),
            .staleRevision
        )
    }

    func testRegexReplaceAllOutputBudgetRefusesPathologicalExpansion() {
        let input = String(repeating: "a", count: 5_000)
        let growth = String(repeating: "x", count: 10_000)
        XCTAssertThrowsError(
            try TesseraCoreBridge.regexReplaceAll(
                text: input,
                pattern: "a",
                replacement: growth,
                matchCase: true,
                dotMatchesNewline: false,
                eol: "LF",
                exceptions: []
            )
        )
    }

    @MainActor
    func testApplyUtf16EditRejectsStaleCanvasGenerationAfterReload() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("canvas-gen.txt")
        try Data("alpha beta\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        let oldGeneration = doc.model.syncedLoadGeneration

        try Data("gamma delta\n".utf8).write(to: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()

        // Canvas submitting offsets captured before the reload must be refused even after syncFromState.
        XCTAssertFalse(
            doc.applyUtf16Edit(
                location: 0,
                length: 5,
                replacement: "stale",
                preserveBreaks: false,
                expectedLoadGeneration: oldGeneration
            )
        )
        XCTAssertEqual(doc.model.text, "gamma delta\n")
    }

    @MainActor
    func testRestoreSnapshotRestoresPriorTextAndMixedEolExceptions() throws {
        let doc = TesseraBoundDocument(fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("undo.txt"))
        doc.applyDecoded(DecodedDocument(
            text: "a\nb\nc",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [EolException(offset: 1, eol: "CRLF")],
            lossless: true
        ))
        let gen = doc.model.syncedLoadGeneration
        let priorText = doc.model.text
        let priorExceptions = doc.model.exceptions

        XCTAssertTrue(doc.applyUtf16Edit(location: 1, length: 1, replacement: "\r\n", preserveBreaks: true))
        XCTAssertTrue(doc.restoreSnapshot(text: priorText, exceptions: priorExceptions, expectedLoadGeneration: gen))
        XCTAssertEqual(doc.model.text, priorText)
        XCTAssertEqual(doc.model.exceptions, priorExceptions)
        XCTAssertFalse(doc.restoreSnapshot(text: "wrong", exceptions: [], expectedLoadGeneration: gen &+ 1))
    }

    func testRegexReplaceAllRejectsExpansionExceedingSixteenMiBEncodedSaveLimit() {
        let line = String(repeating: "a", count: 1_799) + "\n"
        let nineMiB = String(repeating: line, count: 5_000)
        XCTAssertThrowsError(
            try TesseraCoreBridge.regexReplaceAll(
                text: nineMiB,
                pattern: "^.+$",
                replacement: "$0$0",
                matchCase: true,
                dotMatchesNewline: false,
                encoding: "UTF-8",
                eol: "LF",
                exceptions: []
            )
        ) { error in
            XCTAssertTrue(
                error.localizedDescription.contains("save limit"),
                "Unexpected error: \(error.localizedDescription)"
            )
        }
    }

    @MainActor
    func testBytewiseSortDistinguishesPrecomposedAndDecomposedLines() throws {
        let nfc = "é"
        let nfd = "e\u{0301}"
        let doc = TesseraBoundDocument(fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("sort-norm.txt"))
        let input = "\(nfc)\n\(nfd)\n"
        doc.applyDecoded(DecodedDocument(
            text: input,
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        let rev = doc.model.revision
        let sorted = try TesseraCoreBridge.transformLines(
            text: input,
            operation: "sort_asc",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: []
        )
        XCTAssertFalse(sorted.text.utf8.elementsEqual(input.utf8))
        XCTAssertEqual(
            doc.applyLineTransform(text: sorted.text, exceptions: sorted.exceptions, expectedRevision: rev),
            .applied
        )
    }

    @MainActor
    func testReconcileCoalescesCrAndLfAcrossDelete() throws {
        // Case 1: `"a\rb\nc\n"` infers document base EOL "CR" from the first break, with LF exceptions at 3 and 5.
        let crFileURL = FileManager.default.temporaryDirectory.appendingPathComponent("coalesce-cr.txt")
        let crDoc = TesseraBoundDocument(fileURL: crFileURL)
        crDoc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\rb\nc\n".utf8)))
        XCTAssertEqual(crDoc.model.eol, "CR")
        XCTAssertEqual(crDoc.model.text, "a\nb\nc\n")
        XCTAssertEqual(crDoc.model.exceptions, [EolException(offset: 3, eol: "LF"), EolException(offset: 5, eol: "LF")])

        let crEdit = crDoc.applyCanvasEdit(location: 2, length: 1, replacement: "")
        XCTAssertTrue(crEdit.accepted)
        XCTAssertTrue(crEdit.changed)
        XCTAssertEqual(crEdit.widenedLocation, 1)
        XCTAssertEqual(crEdit.widenedLength, 3)
        XCTAssertEqual(crEdit.normalizedReplacement, "\n")
        XCTAssertTrue(crEdit.requiresExplicitTextStorageSync)
        XCTAssertEqual(crDoc.model.text, "a\nc\n")
        XCTAssertEqual(crDoc.model.exceptions, [EolException(offset: 1, eol: "CRLF"), EolException(offset: 3, eol: "LF")])
        let encodedCr = try TesseraCoreBridge.encode(
            text: crDoc.model.text,
            encoding: crDoc.model.encoding,
            eol: crDoc.model.eol,
            exceptions: crDoc.model.exceptions
        )
        XCTAssertEqual(String(decoding: encodedCr, as: UTF8.self), "a\r\nc\n")

        // Case 2: `"x\na\rb\nc\n"` infers document base EOL "LF", with a single CR exception at offset 3.
        let lfFileURL = FileManager.default.temporaryDirectory.appendingPathComponent("coalesce-lf.txt")
        let lfDoc = TesseraBoundDocument(fileURL: lfFileURL)
        lfDoc.applyDecoded(try TesseraCoreBridge.decode(data: Data("x\na\rb\nc\n".utf8)))
        XCTAssertEqual(lfDoc.model.eol, "LF")
        XCTAssertEqual(lfDoc.model.exceptions, [EolException(offset: 3, eol: "CR")])

        let lfEdit = lfDoc.applyCanvasEdit(location: 4, length: 1, replacement: "")
        XCTAssertTrue(lfEdit.accepted)
        XCTAssertEqual(lfEdit.widenedLocation, 3)
        XCTAssertEqual(lfEdit.widenedLength, 3)
        XCTAssertEqual(lfEdit.normalizedReplacement, "\n")
        XCTAssertEqual(lfDoc.model.text, "x\na\nc\n")
        XCTAssertEqual(lfDoc.model.exceptions, [EolException(offset: 3, eol: "CRLF")])
        let encodedLf = try TesseraCoreBridge.encode(
            text: lfDoc.model.text,
            encoding: lfDoc.model.encoding,
            eol: lfDoc.model.eol,
            exceptions: lfDoc.model.exceptions
        )
        XCTAssertEqual(String(decoding: encodedLf, as: UTF8.self), "x\na\r\nc\n")
    }

    @MainActor
    func testOrdinaryMixedEolEditRegistersExceptionRestoringUndo() throws {
        let fileURL = FileManager.default.temporaryDirectory.appendingPathComponent("mixed-undo.txt")
        let doc = TesseraBoundDocument(fileURL: fileURL)
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\rb\nc\n".utf8)))
        let gen = doc.model.syncedLoadGeneration

        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: doc.model.eolEpoch,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Edit 1: ordinary non-CR delete of "b" coalesces \r and \n into \r\n.
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(
            textView,
            shouldChangeTextIn: NSRange(location: 2, length: 1),
            replacementText: ""
        ))
        undoManager.endUndoGrouping()
        XCTAssertEqual(textView.text, "a\nc\n")
        XCTAssertEqual(doc.model.text, "a\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 1, eol: "CRLF"), EolException(offset: 3, eol: "LF")])

        // Edit 2 before SwiftUI re-renders `parent`: inserting "z" shifts mixed-EOL exceptions via delta Undo.
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(
            textView,
            shouldChangeTextIn: NSRange(location: 0, length: 0),
            replacementText: "z"
        ))
        undoManager.endUndoGrouping()
        XCTAssertEqual(textView.text, "za\nc\n")
        XCTAssertEqual(doc.model.text, "za\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 2, eol: "CRLF"), EolException(offset: 4, eol: "LF")])

        undoManager.undo()
        XCTAssertEqual(textView.text, "a\nc\n")
        XCTAssertEqual(doc.model.text, "a\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 1, eol: "CRLF"), EolException(offset: 3, eol: "LF")])

        undoManager.undo()
        XCTAssertEqual(textView.text, "a\nb\nc\n")
        XCTAssertEqual(doc.model.text, "a\nb\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 3, eol: "LF"), EolException(offset: 5, eol: "LF")])

        undoManager.redo()
        XCTAssertEqual(textView.text, "a\nc\n")
        XCTAssertEqual(doc.model.text, "a\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 1, eol: "CRLF"), EolException(offset: 3, eol: "LF")])

        undoManager.redo()
        XCTAssertEqual(textView.text, "za\nc\n")
        XCTAssertEqual(doc.model.text, "za\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 2, eol: "CRLF"), EolException(offset: 4, eol: "LF")])
    }

    @MainActor
    func testNormalizeEolInvalidatesTypingUndoSoMixedEndingsDoNotReturn() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("norm-undo.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\rb\nc\n".utf8)))
        let gen = doc.model.syncedLoadGeneration

        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: doc.model.eolEpoch,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(
            textView,
            shouldChangeTextIn: NSRange(location: 0, length: 0),
            replacementText: "x"
        ))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "xa\nb\nc\n")

        // Normalize all line breaks to LF, bumping eolEpoch and clearing exceptions.
        XCTAssertTrue(doc.updateEol("LF"))
        XCTAssertEqual(doc.model.eol, "LF")
        XCTAssertTrue(doc.model.exceptions.isEmpty)

        // Undoing the prior mixed-EOL edit must be rejected so pre-normalization CR/CRLF endings cannot come back.
        undoManager.undo()
        XCTAssertEqual(doc.model.eol, "LF")
        XCTAssertTrue(doc.model.exceptions.isEmpty)
        XCTAssertEqual(doc.model.text, "xa\nb\nc\n")
    }

    @MainActor
    func testCanvasEditExceedingSixteenMiBSaveLimitIsRejectedBeforeDirtying() {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("limit-canvas.txt")
        )
        let nearLimit = String(repeating: "a", count: TesseraDocumentModel.maxDocumentBytes - 4)
        doc.applyDecoded(DecodedDocument(
            text: nearLimit,
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        XCTAssertFalse(doc.hasUnsavedChanges)

        // Growing past 16 MiB must reject cleanly before mutating the model or dirtying the document.
        let rejected = doc.applyCanvasEdit(
            location: nearLimit.utf16.count,
            length: 0,
            replacement: "12345"
        )
        XCTAssertFalse(rejected.accepted)
        XCTAssertFalse(doc.hasUnsavedChanges)
        XCTAssertEqual(doc.model.text.utf8.count, TesseraDocumentModel.maxDocumentBytes - 4)
        XCTAssertTrue(doc.model.issue?.message.contains("save limit") == true)

        // Switching an 8.5 MiB UTF-8 file to UTF-16 LE (> 17 MiB) must also reject before mutating encoding.
        let tenMiBDoc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("limit-enc.txt")
        )
        tenMiBDoc.applyDecoded(DecodedDocument(
            text: String(repeating: "b", count: 8_500_000),
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        XCTAssertFalse(tenMiBDoc.updateEncoding("UTF-16 LE"))
        XCTAssertEqual(tenMiBDoc.model.encoding, "UTF-8")
        XCTAssertTrue(tenMiBDoc.model.issue?.message.contains("save limit") == true)
    }

    @MainActor
    func testEditAtExactSaveLimitUsesSelectedEncodingUnits() {
        let variants: [(encoding: String, bytesPerUnit: Int, bomBytes: Int, eol: String, exception: String)] = [
            ("UTF-8", 1, 0, "CRLF", "LF"),
            ("UTF-8 BOM", 1, 3, "LF", "CRLF"),
            ("UTF-16 LE", 2, 2, "CR", "CRLF"),
            ("UTF-16 BE", 2, 2, "CRLF", "CR"),
            ("UTF-16 LE No BOM", 2, 0, "LF", "CRLF"),
            ("UTF-16 BE No BOM", 2, 0, "CRLF", "LF"),
        ]
        let prefix = "é\n👩🏾‍💻e\u{301}\n"
        for variant in variants {
            let prefixUnits = variant.bytesPerUnit == 1 ? prefix.utf8.count : prefix.utf16.count
            // One of the two breaks is CRLF, adding one code unit on save.
            let maxUnits = (TesseraDocumentModel.maxDocumentBytes - variant.bomBytes) / variant.bytesPerUnit
            let padding = maxUnits - prefixUnits - 1 - 1
            let exception = EolException(offset: "é".utf8.count, eol: variant.exception)
            let model = TesseraDocumentModel(snapshot: DocumentSnapshot(
                text: prefix + String(repeating: "a", count: padding),
                encoding: variant.encoding,
                eol: variant.eol,
                exceptions: [exception]
            ))

            let exactLimit = model.applyUtf16RangeEdit(location: 0, length: 0, replacement: "x")
            XCTAssertTrue(exactLimit.changed, variant.encoding)
            XCTAssertEqual(model.exceptions, [
                EolException(offset: exception.offset + 1, eol: exception.eol),
            ], variant.encoding)
            let revisionAtLimit = model.revision
            let snapshotAtLimit = model.snapshot

            let overLimit = model.applyUtf16RangeEdit(location: 0, length: 0, replacement: "y")
            XCTAssertFalse(overLimit.accepted, variant.encoding)
            XCTAssertEqual(model.revision, revisionAtLimit, variant.encoding)
            XCTAssertEqual(model.snapshot, snapshotAtLimit, variant.encoding)
            XCTAssertTrue(model.issue?.message.contains("save limit") == true, variant.encoding)
        }
    }

    func testRegexMatchesInsideCrlfHaveDistinctIdentifiableIds() throws {
        let decoded = try TesseraCoreBridge.decode(data: Data("a\r\nb".utf8))
        let result = try TesseraCoreBridge.regexSearch(
            text: decoded.text,
            pattern: "\\r|\\n",
            matchCase: false,
            dotMatchesNewline: false,
            eol: decoded.eol,
            exceptions: decoded.exceptions
        )
        XCTAssertEqual(result.matches.count, 2)
        XCTAssertEqual(Set(result.matches.map(\.id)).count, 2)
    }

    func testBoundedExportFileNameStaysWithinFilesystemComponentLimit() {
        let longStem = String(repeating: "é", count: 160) // 320 UTF-8 bytes
        let sourceURL = FileManager.default.temporaryDirectory
            .appendingPathComponent(longStem)
            .appendingPathExtension("txt")
        let bounded = TesseraDocumentBrowserController.boundedExportFileName(for: sourceURL)
        XCTAssertLessThanOrEqual(bounded.utf8.count, 200)
        XCTAssertTrue(bounded.hasSuffix(".txt"))
        XCTAssertTrue(String(validating: Data(bounded.utf8), as: UTF8.self) != nil)
    }

    @MainActor
    func testCombiningMarkScalarEditAcceptedWhileSurrogatePairRejected() {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("scalars.txt")
        )
        doc.applyDecoded(DecodedDocument(
            text: "e\u{0301} 😀",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        // Deleting the combining acute accent (UTF-16 index 1, length 1) succeeds via unicodeScalars.
        XCTAssertTrue(doc.applyUtf16Edit(location: 1, length: 1, replacement: ""))
        XCTAssertEqual(doc.model.text, "e 😀")
        // Splitting the 2-unit UTF-16 surrogate pair "😀" (index 3 inside "e 😀") must be rejected.
        XCTAssertFalse(doc.applyUtf16Edit(location: 3, length: 1, replacement: "x"))
        XCTAssertEqual(doc.model.text, "e 😀")
    }

    @MainActor
    func testDiscontiguousMultiRangeEditPreservesUnselectedMiddleTextAndUndoRedo() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("multi-range.txt")
        )
        doc.applyDecoded(DecodedDocument(
            text: "ab123cd",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        let gen = doc.model.syncedLoadGeneration
        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: doc.model.eolEpoch,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Discontiguous selection covering "ab" (0..<2) and "cd" (5..<7) with unselected "123" between.
        let discontiguous = [NSValue(range: NSRange(location: 0, length: 2)), NSValue(range: NSRange(location: 5, length: 2))]
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextInRanges: discontiguous, replacementText: "X"))
        undoManager.endUndoGrouping()
        XCTAssertEqual(textView.text, "X123")
        XCTAssertEqual(doc.model.text, "X123")

        undoManager.undo()
        XCTAssertEqual(textView.text, "ab123cd")
        XCTAssertEqual(doc.model.text, "ab123cd")

        undoManager.redo()
        XCTAssertEqual(textView.text, "X123")
        XCTAssertEqual(doc.model.text, "X123")
    }

    func testRegexReplacePreservesEmbeddedNulInCapture() throws {
        let result = try TesseraCoreBridge.regexReplaceAll(
            text: "a\0b",
            pattern: "(a.b)",
            replacement: "$1",
            matchCase: true,
            dotMatchesNewline: true,
            encoding: "UTF-8",
            eol: "LF",
            exceptions: []
        )
        XCTAssertEqual(Array(result.text.utf8), [UInt8(ascii: "a"), 0, UInt8(ascii: "b")])
    }

    @MainActor
    func testDocumentEditingDisabledBlocksMutationsWhileReverting() {
        final class EditingDisabledDoc: TesseraBoundDocument, @unchecked Sendable {
            var forceDisabled = true
            override var documentState: UIDocument.State {
                forceDisabled ? .editingDisabled : .normal
            }
        }
        let doc = EditingDisabledDoc(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("editing-disabled.txt")
        )
        doc.applyDecoded(DecodedDocument(
            text: "seed\n",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        XCTAssertFalse(doc.applyCanvasEdit(location: 0, length: 0, replacement: "x").accepted)
        XCTAssertFalse(doc.updateText("changed\n"))
        XCTAssertFalse(doc.updateEncoding("UTF-8 BOM"))
        XCTAssertFalse(doc.updateEol("CRLF"))
        XCTAssertFalse(doc.convertToUtf8())
        XCTAssertEqual(doc.applyReplaceAll(text: "other\n", exceptions: [], expectedRevision: doc.model.revision), .staleRevision)
        XCTAssertEqual(doc.model.text, "seed\n")
    }

    @MainActor
    func testFailedSaveSyncFromStatePreservesEolEpochAndUndoHistory() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("failed-save-undo.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\rb\nc\n".utf8)))
        let gen = doc.model.syncedLoadGeneration
        let epochBefore = doc.model.eolEpoch

        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: doc.model.eolEpoch,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(location: loc, length: len, replacement: rep, preserveBreaks: preserveBreaks, expectedLoadGeneration: expectedGen)
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(location: loc, replaceLength: repLen, fragment: fragment, exceptionDelta: delta, expectedLoadGeneration: expectedGen, expectedEolEpoch: expectedEpoch)
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(segments: segments, expectedLoadGeneration: expectedGen, expectedEolEpoch: expectedEpoch)
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = epochBefore
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 2, length: 1), replacementText: ""))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "a\nc\n")

        // Simulate failed save calling syncFromState() with no load generation increment.
        doc.syncFromState()
        XCTAssertEqual(doc.model.eolEpoch, epochBefore)

        undoManager.undo()
        XCTAssertEqual(doc.model.text, "a\nb\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 3, eol: "LF"), EolException(offset: 5, eol: "LF")])
    }

    @MainActor
    func testUtf8RecoveryRejectsExpansionPastSixteenMiBSaveLimit() {
        // 9,000,000 accented 'é' characters fit in 9 MB (UTF-8 18 MB > 16 MiB).
        let bigAccented = String(repeating: "é", count: 9_000_000)

        let losslessDoc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("utf8-recovery-limit.txt")
        )
        losslessDoc.applyDecoded(DecodedDocument(
            text: bigAccented,
            encoding: "Windows-1252",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        XCTAssertFalse(losslessDoc.convertToUtf8())
        XCTAssertEqual(losslessDoc.model.encoding, "Windows-1252")
        XCTAssertTrue(losslessDoc.model.issue?.message.contains("save limit") == true)

        let lossyDoc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("lossy-unlock-limit.txt")
        )
        lossyDoc.applyDecoded(DecodedDocument(
            text: bigAccented,
            encoding: "Windows-1252",
            eol: "LF",
            exceptions: [],
            lossless: false
        ))
        XCTAssertFalse(lossyDoc.confirmLossyDecodeOverwriteToUtf8())
        XCTAssertEqual(lossyDoc.model.encoding, "Windows-1252")
        XCTAssertFalse(lossyDoc.model.lossless)
        XCTAssertTrue(lossyDoc.model.issue?.message.contains("save limit") == true)
    }

    @MainActor
    func testNormalizeLineEndingsReturnsFalseWhenCrlfExpansionExceedsSaveLimit() {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("norm-limit.txt")
        )
        // ~15.83 MiB with 405,000 LF breaks (< 500k line break limit) -> normalizing to CRLF pushes encoded size past 16 MiB.
        let line = String(repeating: "a", count: 40) + "\n"
        let lfBody = String(repeating: line, count: 405_000)
        doc.applyDecoded(DecodedDocument(
            text: lfBody,
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [EolException(offset: 40, eol: "CRLF")],
            lossless: true
        ))
        XCTAssertFalse(doc.updateEol("CRLF"))
        XCTAssertEqual(doc.model.eol, "LF")
        XCTAssertTrue(doc.model.issue?.message.contains("save limit") == true)
    }

    @MainActor
    func testMultiRangePasteExceedingSaveLimitIsAtomicAndDropsNoText() {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("atomic-multi.txt")
        )
        // Near 16 MiB: deleting "cd" removes 2 bytes, pasting two CRLF newlines adds 4 encoded
        // bytes (3 UTF-8 + 1 CRLF delta), pushing encoded output past 16 MiB.
        let stem = String(repeating: "a", count: TesseraDocumentModel.maxDocumentBytes - 7)
        let original = "ab123cd" + stem
        doc.applyDecoded(DecodedDocument(
            text: original,
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        XCTAssertFalse(doc.hasUnsavedChanges)

        let ranges = [(location: 0, length: 2), (location: 5, length: 2)]
        let result = doc.applyMultiRangeCanvasEdit(
            ranges: ranges,
            replacement: "x\r\ny\r\nz",
            preserveBreaks: true
        )
        XCTAssertFalse(result.accepted)
        XCTAssertFalse(doc.hasUnsavedChanges)
        XCTAssertEqual(doc.model.text.utf8.count, original.utf8.count)
        XCTAssertTrue(doc.model.text.hasPrefix("ab123cd"))
        XCTAssertTrue(doc.model.exceptions.isEmpty)
        XCTAssertTrue(doc.model.issue?.message.contains("save limit") == true)
    }

    @MainActor
    func testReplaceAllAndLineTransformAreUndoableWithoutClearingPriorTypingUndo() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("bulk-undo.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\rb\nfoo".utf8)))
        let gen = doc.model.syncedLoadGeneration

        func makeRepresentable() -> TesseraTextView {
            TesseraTextView(
                text: doc.model.text,
                revision: doc.model.revision,
                loadGeneration: gen,
                eolEpoch: doc.model.eolEpoch,
                latestBulkEdit: doc.model.latestBulkEdit,
                wrapLines: true,
                isEditable: true,
                onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                    doc.applyMultiRangeCanvasEdit(
                        ranges: ranges,
                        replacement: rep,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: expectedGen
                    )
                },
                onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                    doc.applyCanvasEdit(
                        location: loc,
                        length: len,
                        replacement: rep,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: expectedGen
                    )
                },
                onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                    doc.applyUndoDelta(
                        location: loc,
                        replaceLength: repLen,
                        fragment: fragment,
                        exceptionDelta: delta,
                        expectedLoadGeneration: expectedGen,
                        expectedEolEpoch: expectedEpoch
                    )
                },
                onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                    doc.applyBatchUndoDelta(
                        segments: segments,
                        expectedLoadGeneration: expectedGen,
                        expectedEolEpoch: expectedEpoch
                    )
                },
                onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
                onFallbackTextChange: { updated, expectedGen in
                    _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
                }
            )
        }

        let coordinator = makeRepresentable().makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Step 1: typing edit in mixed-EOL doc.
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 0, length: 0), replacementText: "Z"))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "Za\nb\nfoo")
        let epochAfterTyping = doc.model.eolEpoch

        // Step 2: Replace All must remain undoable and must not bump eolEpoch or wipe prior Undo.
        let replaced = try TesseraCoreBridge.regexReplaceAll(
            text: doc.model.text,
            pattern: "foo",
            replacement: "bar",
            matchCase: true,
            dotMatchesNewline: false,
            encoding: doc.model.encoding,
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertEqual(
            doc.applyReplaceAll(text: replaced.text, exceptions: replaced.exceptions, expectedRevision: doc.model.revision),
            .applied
        )
        XCTAssertEqual(doc.model.eolEpoch, epochAfterTyping)
        coordinator.parent = makeRepresentable()
        undoManager.beginUndoGrouping()
        XCTAssertTrue(coordinator.applyPendingBulkEditIfNeeded(on: textView, bulkEdit: doc.model.latestBulkEdit))
        undoManager.endUndoGrouping()
        doc.clearBulkEditIfMatching(doc.model.latestBulkEdit?.id ?? 0)
        XCTAssertEqual(textView.text, "Za\nb\nbar")

        // Undo Replace All, then undo earlier typing.
        undoManager.undo()
        XCTAssertEqual(textView.text, "Za\nb\nfoo")
        XCTAssertEqual(doc.model.text, "Za\nb\nfoo")

        undoManager.undo()
        XCTAssertEqual(textView.text, "a\nb\nfoo")
        XCTAssertEqual(doc.model.text, "a\nb\nfoo")

        // Redo both cleanly.
        undoManager.redo()
        XCTAssertEqual(doc.model.text, "Za\nb\nfoo")
        undoManager.redo()
        XCTAssertEqual(doc.model.text, "Za\nb\nbar")
    }

    @MainActor
    func testLossyOverwriteConsentCapturedBeforeReloadIsRejectedAfterReload() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("lossy-reload.txt")
        try Data("v1-disk\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        doc.applyDecoded(DecodedDocument(
            text: "bad\u{FFFD}v1",
            encoding: "Windows-1252",
            eol: "LF",
            exceptions: [],
            lossless: false
        ))
        XCTAssertFalse(doc.model.lossless)
        let consentGeneration = doc.model.syncedLoadGeneration

        // Reload new disk bytes before the user confirms the unlock dialog.
        try Data("v2-reloaded\n".utf8).write(to: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertNotEqual(doc.model.syncedLoadGeneration, consentGeneration)

        // Prior consent must be rejected even though syncFromState already updated syncedLoadGeneration.
        XCTAssertFalse(doc.confirmLossyDecodeOverwriteToUtf8(expectedLoadGeneration: consentGeneration))
        XCTAssertEqual(doc.model.text, "v2-reloaded\n")
        XCTAssertTrue(doc.model.issue?.message.contains("reloaded") == true)
    }

    func testWriteBoundReportsDirectoryNotWritableInReadOnlyParentDir() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: dir.path)
            try? FileManager.default.removeItem(at: dir)
        }

        let fileURL = dir.appendingPathComponent("scoped.txt")
        try Data("v1\n".utf8).write(to: fileURL)
        let readResult = try TesseraCoreBridge.readBound(url: fileURL)

        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: dir.path)
        XCTAssertThrowsError(try TesseraCoreBridge.writeBound(
            url: fileURL,
            binding: readResult.binding,
            text: "v2\n",
            encoding: "UTF-8",
            eol: "LF"
        )) { error in
            guard case TesseraCoreError.directoryNotWritable = error else {
                XCTFail("Expected TesseraCoreError.directoryNotWritable, got \(error)")
                return
            }
        }
    }

    @MainActor
    func testDirectoryNotWritablePreservesOriginalAndAllowsSafeExportCopy() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let exportDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: exportDir, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: dir.path)
            try? FileManager.default.removeItem(at: dir)
            try? FileManager.default.removeItem(at: exportDir)
        }

        let fileURL = dir.appendingPathComponent("file-scoped.txt")
        try Data("original\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertTrue(doc.updateText("edited-in-memory\n"))

        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: dir.path)
        let payload = try doc.contents(forType: "public.plain-text")
        var thrownError: Error?
        do {
            try doc.writeContents(payload, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
            XCTFail("Expected writeContents to fail with DirectoryNotWritable")
        } catch {
            thrownError = error
            doc.handleError(error, userInteractionPermitted: false)
        }
        guard case .directoryNotWritable = thrownError as? TesseraCoreError else {
            XCTFail("Expected TesseraCoreError.directoryNotWritable, got \(String(describing: thrownError))")
            return
        }
        doc.syncFromState()
        XCTAssertTrue(doc.model.issue?.kind == .directoryNotWritable)
        XCTAssertEqual(try String(contentsOf: fileURL, encoding: .utf8), "original\n")

        // "Save a Copy…" exports cleanly via safe_save into another writable folder without altering original.
        let copyURL = exportDir.appendingPathComponent("file-scoped-copy.txt")
        try doc.exportCopy(to: copyURL, convertToUtf8: false, allowLossy: false)
        XCTAssertEqual(try String(contentsOf: copyURL, encoding: .utf8), "edited-in-memory\n")
        XCTAssertEqual(try String(contentsOf: fileURL, encoding: .utf8), "original\n")
    }

    @MainActor
    func testExternalImportRevealDeduplicatesBothCallbackOrders() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let inboxURL = dir.appendingPathComponent("Inbox-doc.txt")
        let importedURL = dir.appendingPathComponent("Imported-doc.txt")
        try Data("hello\n".utf8).write(to: inboxURL)
        try Data("hello\n".utf8).write(to: importedURL)

        // Order A: didImportDocumentAt fires before revealDocument completion runs.
        let browserA = TesseraDocumentBrowserController(forOpening: nil)
        var openedA: [URL] = []
        browserA.presentDocumentOverride = { openedA.append($0) }
        var revealHandlerA: ((URL?, Error?) -> Void)?
        browserA.revealDocumentOverride = { _, completion in
            revealHandlerA = completion
        }
        browserA.openExternalURL(inboxURL)
        await browserA.handleImportedDocument(sourceURL: inboxURL, destinationURL: importedURL)
        revealHandlerA?(importedURL, nil)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(openedA, [importedURL])
        XCTAssertTrue(browserA.queuedExternalURLs.isEmpty)

        // Order B: revealDocument completion finishes before didImportDocumentAt arrives.
        let browserB = TesseraDocumentBrowserController(forOpening: nil)
        var openedB: [URL] = []
        browserB.presentDocumentOverride = { openedB.append($0) }
        browserB.revealDocumentOverride = { _, completion in
            completion(importedURL, nil)
        }
        browserB.openExternalURL(inboxURL)
        try await Task.sleep(for: .milliseconds(50))
        await browserB.handleImportedDocument(sourceURL: inboxURL, destinationURL: importedURL)
        XCTAssertEqual(openedB, [importedURL])
        XCTAssertTrue(browserB.queuedExternalURLs.isEmpty)

        // Document creation / standalone didImportDocumentAt still opens normally.
        let createdURL = dir.appendingPathComponent("Created.txt")
        try Data("".utf8).write(to: createdURL)
        await browserB.handleImportedDocument(sourceURL: inboxURL, destinationURL: createdURL)
        XCTAssertEqual(openedB, [importedURL, createdURL])
    }

    @MainActor
    func testMultiRangeAdjacentDeleteAcrossCrAndLfPreservesSurvivingLf() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("adjacent-multi.txt")
        let diskBytes = Data([0x0D, 0x58, 0x0A, 0x59]) // \rX\nY (first break CR -> CR default, LF exception at 2)
        try diskBytes.write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertEqual(doc.model.eol, "CR")
        XCTAssertEqual(doc.model.text, "\nX\nY")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 2, eol: "LF")])

        let gen = doc.model.syncedLoadGeneration
        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: doc.model.eolEpoch,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Delete `\r` (0..<1) and `X` (1..<2) as two disjoint ranges simultaneously:
        // surviving `\n` at offset 2 must remain `\nY` rather than merging with `\r` and being dropped.
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(
            textView,
            shouldChangeTextInRanges: [NSValue(range: NSRange(location: 0, length: 1)), NSValue(range: NSRange(location: 1, length: 1))],
            replacementText: ""
        ))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "\nY")
        XCTAssertEqual(textView.text, "\nY")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 0, eol: "LF")])
        let savedBytes = try TesseraCoreBridge.encode(
            text: doc.model.text,
            encoding: doc.model.encoding,
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertEqual(savedBytes, Data("\nY".utf8))

        undoManager.undo()
        XCTAssertEqual(doc.model.text, "\nX\nY")
        XCTAssertEqual(textView.text, "\nX\nY")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 2, eol: "LF")])
    }

    private nonisolated static func waitOnGate(
        started: DispatchSemaphore,
        release: DispatchSemaphore
    ) -> Int {
        started.signal()
        release.wait()
        return 42
    }

    @MainActor
    func testBoundedBackgroundOperationBlocksConcurrentStackingAfterCallerCancellation() async throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("bg-gate.txt")
        )
        let started = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)

        let taskA = Task { @MainActor in
            try await doc.runBoundedBackgroundOperation {
                Self.waitOnGate(started: started, release: release)
            }
        }
        await Task.detached {
            Self.waitForSemaphore(started)
        }.value
        XCTAssertTrue(doc.model.isBackgroundOperationRunning)

        // Cancel caller task (simulating sheet dismiss) while background Rust work is still running.
        taskA.cancel()
        let second = try await doc.runBoundedBackgroundOperation { 99 }
        XCTAssertNil(second)
        XCTAssertTrue(doc.model.isBackgroundOperationRunning)

        release.signal()
        _ = try? await taskA.value
        XCTAssertFalse(doc.model.isBackgroundOperationRunning)

        let next = try await doc.runBoundedBackgroundOperation { 7 }
        XCTAssertEqual(next, 7)
    }

    private nonisolated static func waitForSemaphore(_ sem: DispatchSemaphore) {
        sem.wait()
    }

    @MainActor
    func testEncodingChangeInvalidatesPriorUndoAndRejectedUndoClearsStack() async throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("enc-undo.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\rb\nc\n".utf8)))
        let gen = doc.model.syncedLoadGeneration
        let epochBefore = doc.model.eolEpoch
        var rejectUndo = false

        func makeRepresentable() -> TesseraTextView {
            TesseraTextView(
                text: doc.model.text,
                revision: doc.model.revision,
                loadGeneration: gen,
                eolEpoch: doc.model.eolEpoch,
                latestBulkEdit: doc.model.latestBulkEdit,
                wrapLines: true,
                isEditable: true,
                onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                    doc.applyMultiRangeCanvasEdit(
                        ranges: ranges,
                        replacement: rep,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: expectedGen
                    )
                },
                onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                    doc.applyCanvasEdit(
                        location: loc,
                        length: len,
                        replacement: rep,
                        preserveBreaks: preserveBreaks,
                        expectedLoadGeneration: expectedGen
                    )
                },
                onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                    guard !rejectUndo else { return nil }
                    return doc.applyUndoDelta(
                        location: loc,
                        replaceLength: repLen,
                        fragment: fragment,
                        exceptionDelta: delta,
                        expectedLoadGeneration: expectedGen,
                        expectedEolEpoch: expectedEpoch
                    )
                },
                onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                    guard !rejectUndo else { return nil }
                    return doc.applyBatchUndoDelta(
                        segments: segments,
                        expectedLoadGeneration: expectedGen,
                        expectedEolEpoch: expectedEpoch
                    )
                },
                onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
                onFallbackTextChange: { updated, expectedGen in
                    _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
                }
            )
        }
        let coordinator = makeRepresentable().makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = epochBefore
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Edit 1 & Edit 2 in a mixed-EOL doc register delta undo groups.
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 0, length: 0), replacementText: "A"))
        undoManager.endUndoGrouping()
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 1, length: 0), replacementText: "B"))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "ABa\nb\nc\n")
        XCTAssertTrue(undoManager.canUndo)

        // Switching encoding bumps eolEpoch so pre-conversion undo frames are invalidated.
        XCTAssertTrue(doc.updateEncoding("UTF-16 LE"))
        XCTAssertNotEqual(doc.model.eolEpoch, epochBefore)

        // Firing Undo against the stale epoch fails cleanly without reverting text or allowing older frames.
        undoManager.undo()
        undoManager.undo()
        XCTAssertEqual(doc.model.text, "ABa\nb\nc\n")
        try await Task.sleep(for: .milliseconds(20))
        XCTAssertFalse(undoManager.canUndo)

        // Sync coordinator & representable to new epoch and test direct rejected-undo clearing when an older frame sits below it.
        coordinator.parent = makeRepresentable()
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 0, length: 0), replacementText: "C"))
        undoManager.endUndoGrouping()
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 1, length: 0), replacementText: "D"))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "CDABa\nb\nc\n")

        rejectUndo = true
        undoManager.undo()
        // Even a second synchronous undo before the deferred stack clear must not expose "C".
        undoManager.undo()
        XCTAssertEqual(doc.model.text, "CDABa\nb\nc\n")
        try await Task.sleep(for: .milliseconds(20))
        XCTAssertFalse(undoManager.canUndo)
    }

    func testDecodeRejectsPathologicalLineBreakAndExceptionCounts() {
        let tooManyBreaks = Data(repeating: 0x0A, count: 500_005)
        XCTAssertThrowsError(try TesseraCoreBridge.decode(data: tooManyBreaks))

        var mixedBytes = Data([0x0D, 0x0A])
        mixedBytes.reserveCapacity(400_010)
        for i in 0...200_000 {
            if i.isMultiple(of: 2) {
                mixedBytes.append(contentsOf: [0x61, 0x0A])
            } else {
                mixedBytes.append(contentsOf: [0x62, 0x0D])
            }
        }
        XCTAssertThrowsError(try TesseraCoreBridge.decode(data: mixedBytes))
    }

    @MainActor
    func testEditAndSaveRejectLineBreaksExceedingReopenLimit() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("line-limit.txt")
        try Data("seed\n".utf8).write(to: fileURL)
        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertFalse(doc.hasUnsavedChanges)

        let overflow = String(repeating: "\n", count: TesseraDocumentModel.maxLineBreaks + 1)
        let rejected = doc.applyCanvasEdit(location: 5, length: 0, replacement: overflow)
        XCTAssertFalse(rejected.accepted)
        XCTAssertFalse(doc.hasUnsavedChanges)
        XCTAssertEqual(doc.model.text, "seed\n")
        XCTAssertTrue(doc.model.issue?.message.contains("line break") == true)

        XCTAssertThrowsError(try TesseraCoreBridge.writeBound(
            url: fileURL,
            binding: nil,
            text: overflow,
            encoding: "UTF-8",
            eol: "LF"
        ))
        XCTAssertEqual(try String(contentsOf: fileURL, encoding: .utf8), "seed\n")
    }

    func testSupportedEncodingsRoundTripThroughAutodetection() throws {
        XCTAssertFalse(TesseraCoreBridge.supportedEncodings.contains("UTF-16 LE No BOM"))
        XCTAssertFalse(TesseraCoreBridge.supportedEncodings.contains("UTF-16 BE No BOM"))
        let sample = "Hello café 123\r\nSecond line"
        let normalizedSample = "Hello café 123\nSecond line"
        let unicodeExtendedSample = "Ā Hello café 123\nSecond line"

        for encoding in TesseraCoreBridge.supportedEncodings {
            let data = try TesseraCoreBridge.encode(
                text: normalizedSample,
                encoding: encoding,
                eol: "CRLF"
            )
            let decoded = try TesseraCoreBridge.decode(data: data)
            XCTAssertTrue(decoded.lossless, "Expected lossless decode for \(encoding)")
            XCTAssertEqual(decoded.text, normalizedSample, "Text mismatch for \(encoding)")
            let expectedEolDecoded = try TesseraCoreBridge.decode(
                data: try TesseraCoreBridge.encode(text: "Line 1\nLine 2\n", encoding: encoding, eol: "CRLF")
            )
            XCTAssertEqual(expectedEolDecoded.eol, "CRLF")
            _ = sample
        }

        for unicodeEncoding in ["UTF-8", "UTF-8 BOM", "UTF-16 LE", "UTF-16 BE"] {
            let data = try TesseraCoreBridge.encode(
                text: unicodeExtendedSample,
                encoding: unicodeEncoding,
                eol: "CRLF"
            )
            let decoded = try TesseraCoreBridge.decode(data: data)
            XCTAssertTrue(decoded.lossless, "Expected lossless decode for \(unicodeEncoding)")
            XCTAssertEqual(decoded.text, unicodeExtendedSample, "Extended Unicode mismatch for \(unicodeEncoding)")
        }
    }

    @MainActor
    func testFallbackUpdateTextCoalescesAdjacentCrAndLfInMixedDocument() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("fallback-coalesce.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("a\nX\rb\nc\n".utf8)))
        XCTAssertEqual(doc.model.eol, "LF")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 3, eol: "CR")])

        // Deleting `b` between `\r` (offset 3) and `\n` (offset 5) via fallback `updateText`
        // must coalesce `\r` + `\n` into `\r\n`, matching incremental range edits.
        XCTAssertTrue(doc.updateText("a\nX\n\nc\n"))
        XCTAssertEqual(doc.model.text, "a\nX\nc\n")
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 3, eol: "CRLF")])
        let encoded = try TesseraCoreBridge.encode(
            text: doc.model.text,
            encoding: doc.model.encoding,
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertEqual(encoded, Data("a\nX\r\nc\n".utf8))
    }

    @MainActor
    func testNonBreakKeystrokeFastPathMatchesMixedEolExpectations() throws {
        // Construct a document with 50,000 mixed-EOL exceptions and verify typing after the last break
        // and before earlier breaks preserves exact offsets without JSON round-trip overhead.
        var builder = String()
        var exceptions: [EolException] = []
        let excCount = 50_000
        builder.reserveCapacity(excCount * 2 + 16)
        exceptions.reserveCapacity(excCount)
        for idx in 0..<excCount {
            exceptions.append(EolException(offset: idx * 2 + 1, eol: "CRLF"))
            builder.append("a\n")
        }
        builder.append("tail")

        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("fast-path.txt")
        )
        doc.applyDecoded(DecodedDocument(
            text: builder,
            encoding: "UTF-8",
            eol: "LF",
            exceptions: exceptions,
            lossless: true
        ))

        let tailEdit = doc.applyCanvasEdit(location: builder.utf16.count, length: 0, replacement: "!")
        XCTAssertTrue(tailEdit.accepted)
        XCTAssertTrue(tailEdit.changed)
        XCTAssertEqual(doc.model.exceptions.last, EolException(offset: (excCount - 1) * 2 + 1, eol: "CRLF"))

        let headEdit = doc.applyCanvasEdit(location: 0, length: 0, replacement: "ZZ")
        XCTAssertTrue(headEdit.accepted)
        XCTAssertTrue(headEdit.changed)
        XCTAssertEqual(doc.model.exceptions.first, EolException(offset: 3, eol: "CRLF"))
        XCTAssertEqual(doc.model.exceptions.last, EolException(offset: (excCount - 1) * 2 + 3, eol: "CRLF"))
    }

    @MainActor
    func testStaleAutosaveCannotConsumeLossyApprovalForNewText() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data("unmodified".utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        let document = TesseraBoundDocument(fileURL: url)
        try document.read(from: url)
        document.syncFromState()
        XCTAssertTrue(document.updateEncoding("Windows-1252"))
        XCTAssertTrue(document.updateText("old 😀"))
        let stale = try document.contents(forType: "public.plain-text")
        XCTAssertTrue(document.updateText("new 😀"))
        XCTAssertTrue(document.allowLossySaveOnce(for: document.model.version))
        XCTAssertThrowsError(try document.writeContents(stale, andAttributes: nil, safelyTo: url, for: .forOverwriting))
        XCTAssertEqual(try Data(contentsOf: url), Data("unmodified".utf8))
        let approved = try document.contents(forType: "public.plain-text")
        try document.writeContents(approved, andAttributes: nil, safelyTo: url, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: url), Data("new ?".utf8))
        XCTAssertThrowsError(try document.writeContents(approved, andAttributes: nil, safelyTo: url, for: .forOverwriting))
    }

    @MainActor
    func testFailedSaveBeforeWritingRevokesLossyApproval() async throws {
        final class RefusingSave: TesseraBoundDocument, @unchecked Sendable {
            override func save(to url: URL, for operation: UIDocument.SaveOperation, completionHandler: ((Bool) -> Void)? = nil) {
                completionHandler?(false)
            }
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data("unchanged".utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        let document = RefusingSave(fileURL: url)
        try document.read(from: url)
        document.syncFromState()
        XCTAssertTrue(document.updateEncoding("Windows-1252"))
        XCTAssertTrue(document.updateText("unsafe 😀"))
        XCTAssertTrue(document.allowLossySaveOnce(for: document.model.version))
        let outcome = await document.closeForEditor()
        XCTAssertEqual(outcome, .saveFailed)
        let pending = try document.contents(forType: "public.plain-text")
        XCTAssertThrowsError(try document.writeContents(pending, andAttributes: nil, safelyTo: url, for: .forOverwriting))
        XCTAssertEqual(try Data(contentsOf: url), Data("unchanged".utf8))
    }

    @MainActor
    func testReloadDuringSaveDoesNotOfferRecoveryForNewDocument() async throws {
        final class ReloadingDocument: TesseraBoundDocument, @unchecked Sendable {
            override func save(to url: URL, for operation: UIDocument.SaveOperation, completionHandler: ((Bool) -> Void)? = nil) {
                XCTAssertNoThrow(try read(from: url))
                completionHandler?(false)
            }
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data("reloaded".utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        let document = ReloadingDocument(fileURL: url)
        XCTAssertTrue(document.updateText("edit"))
        let outcome = await document.closeForEditor()
        XCTAssertEqual(outcome, .keptOpen)
        XCTAssertEqual(document.model.text, "reloaded")
        XCTAssertFalse(document.model.isClosing)
    }

    @MainActor
    func testFindAndReplaceKeepTheirSizeDuringOperations() {
        for width in [320.0, 390.0, 1024.0] {
            for typeSize in [DynamicTypeSize.large, .accessibility3] {
                func size(running: Bool, replacing: Bool) -> CGSize {
                    let bar = InlineFindBar(
                        pattern: .constant("alpha"), replacement: .constant("beta"),
                        matchCase: .constant(false), dotMatchesNewline: .constant(false),
                        showReplaceRow: .constant(true), matches: [], currentMatchIndex: 0,
                        truncated: false, isRunning: running, isReplacing: replacing, isReadOnly: false,
                        onFindMatches: {}, onPreviousMatch: {}, onNextMatch: {},
                        onReplaceAll: {}, onOpenAllMatches: {}, onClose: {}
                    ).dynamicTypeSize(typeSize)
                    return UIHostingController(rootView: bar).sizeThatFits(in: CGSize(width: width, height: 1000))
                }
                let idle = size(running: false, replacing: false)
                XCTAssertEqual(size(running: true, replacing: false), idle)
                XCTAssertEqual(size(running: true, replacing: true), idle)
            }
        }
    }

    @MainActor
    func testStatusBarFitsEveryIPhoneWidthWithoutScrolling() throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func scrolls(_ view: UIView) -> Bool {
            view is UIScrollView || view.subviews.contains(where: scrolls)
        }
        func bar(encoding: String, eol: String, width: Double) -> UIView {
            let host = UIHostingController(rootView: EditorTelemetryBar(
                cursorLine: 500_001, cursorColumn: 120,
                stats: TextStats(lines: 500_001, words: 8_388_608, chars: 16_777_216, bytes: 16_777_216),
                encoding: encoding, eol: eol, hasMixedEols: false,
                wrapLines: .constant(true), showLineNumbers: .constant(true), isClosing: false,
                onOpenInspector: {}, onOpenGoToLine: {}
            ).dynamicTypeSize(.large))
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: width, height: 100)
            window.rootViewController = host
            window.isHidden = false
            window.layoutIfNeeded()
            window.isHidden = true
            return window
        }
        for width in [375.0, 390.0, 402.0, 440.0] {
            XCTAssertFalse(scrolls(bar(encoding: "UTF-8", eol: "LF", width: width)), "UTF-8 at \(width)")
            XCTAssertFalse(scrolls(bar(encoding: "Windows-1252", eol: "CRLF", width: width)), "Windows-1252 at \(width)")
        }
        // The check itself must be able to fail: this encoding name cannot fit.
        XCTAssertTrue(scrolls(bar(encoding: String(repeating: "W", count: 60), eol: "CRLF", width: 375)))
    }

    @MainActor
    func testEditorBarsKeepTheirSizeAsCountsAndWrappingChange() {
        for width in [320.0, 390.0, 1024.0] {
            for typeSize in [DynamicTypeSize.large, .accessibility3] {
                let proposal = CGSize(width: width, height: 1000)
                func telemetry(_ full: Bool) -> CGSize {
                    UIHostingController(rootView: EditorTelemetryBar(
                        cursorLine: full ? 500_001 : 1,
                        cursorColumn: full ? 120 : 1,
                        stats: TextStats(
                            lines: full ? 500_001 : 1,
                            words: full ? 8_388_608 : 0,
                            chars: full ? 16_777_216 : 0,
                            bytes: full ? 16_777_216 : 0
                        ),
                        encoding: "Windows-1252",
                        eol: "CRLF",
                        hasMixedEols: false,
                        wrapLines: .constant(full),
                        showLineNumbers: .constant(!full),
                        isClosing: false,
                        onOpenInspector: {},
                        onOpenGoToLine: {}
                    ).dynamicTypeSize(typeSize)).sizeThatFits(in: proposal)
                }
                let context = "width \(width) type \(typeSize)"
                let small = telemetry(false)
                let large = telemetry(true)
                XCTAssertEqual(large, small, context)
                XCTAssertLessThanOrEqual(large.width, width, context)
                XCTAssertGreaterThanOrEqual(large.height, 44, context)
            }
        }
    }

    @MainActor
    func testFailedDiscardCloseKeepsEditsAndDirtyState() async throws {
        final class RefusingDocument: TesseraBoundDocument, @unchecked Sendable {
            override func close(completionHandler: ((Bool) -> Void)? = nil) {
                completionHandler?(false)
            }
        }

        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let document = RefusingDocument(fileURL: url)
        XCTAssertTrue(document.updateText("unsaved"))
        XCTAssertTrue(document.hasUnsavedChanges)
        let before = document.model.snapshot
        let outcome = await document.closeForEditor(discarding: document.model.version)
        XCTAssertEqual(outcome, .keptOpen)
        XCTAssertFalse(document.model.isClosing)
        XCTAssertEqual(document.model.snapshot, before)
        XCTAssertTrue(document.hasUnsavedChanges)
        XCTAssertTrue(document.updateText("still editable"))
    }

    @MainActor
    func testOldRecoveryChoiceCannotDiscardOrApproveALaterRevision() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let document = TesseraBoundDocument(fileURL: url)
        XCTAssertTrue(document.updateText("copy being exported"))
        let exported = document.model.version
        XCTAssertTrue(document.updateText("changed while picking"))
        XCTAssertFalse(document.allowLossySaveOnce(for: exported))
        let rejected = await document.closeForEditor(discarding: exported)
        XCTAssertEqual(rejected, .keptOpen)
        XCTAssertTrue(document.hasUnsavedChanges)
        XCTAssertFalse(document.model.isClosing)
        XCTAssertEqual(document.model.text, "changed while picking")

        try Data("new on disk".utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        let beforeReload = document.model.version
        try document.read(from: url)
        XCTAssertFalse(document.allowLossySaveOnce(for: beforeReload))
        XCTAssertEqual(document.model.text, "new on disk")
        XCTAssertNotEqual(document.model.version.loadGeneration, beforeReload.loadGeneration)
    }

    @MainActor
    func testExternalURLDuringDismissalDrainsWithoutAnotherCallback() async throws {
        // Control UIKit's short transition window even when the simulator disables animations.
        final class Modal: UIViewController {
            var dismissing = false
            override var isBeingDismissed: Bool { dismissing || super.isBeingDismissed }
        }

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let browser = TesseraDocumentBrowserController(forOpening: nil)
        window.rootViewController = browser
        window.isHidden = false
        defer { window.isHidden = true }

        let modal = Modal()
        modal.modalPresentationStyle = .overFullScreen
        await withCheckedContinuation { done in
            browser.present(modal, animated: false) { done.resume() }
        }
        modal.dismissing = true
        XCTAssertTrue(browser.presentedViewController === modal)
        let incoming = FileManager.default.temporaryDirectory.appendingPathComponent("incoming.txt")
        var revealed: [URL] = []
        browser.revealDocumentOverride = { url, _ in revealed.append(url) }
        browser.openExternalURL(incoming)
        browser.openExternalURL(incoming)
        XCTAssertEqual(browser.queuedExternalURLs, [incoming])
        modal.dismissing = false
        modal.dismiss(animated: false)
        let deadline = ContinuousClock.now + .seconds(3)
        while revealed.isEmpty && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertEqual(revealed, [incoming])
        XCTAssertTrue(browser.queuedExternalURLs.isEmpty)
    }

    @MainActor
    func testSceneURLRelayQueuesMultipleIncomingURLsBeforeControllerAttaches() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let u1 = dir.appendingPathComponent("first.txt")
        let u2 = dir.appendingPathComponent("second.txt")
        try Data("1\n".utf8).write(to: u1)
        try Data("2\n".utf8).write(to: u2)

        let relay = SceneURLRelay()
        relay.handleIncomingURL(u1)
        relay.handleIncomingURL(u2)
        XCTAssertEqual(relay.pendingURLs, [u1, u2])

        let browser = TesseraDocumentBrowserController(forOpening: nil)
        var presented: [URL] = []
        var handlers: [URL: (URL?, Error?) -> Void] = [:]
        browser.presentDocumentOverride = { presented.append($0) }
        browser.revealDocumentOverride = { url, handler in
            handlers[url] = handler
        }

        relay.attach(browser)
        XCTAssertTrue(relay.pendingURLs.isEmpty)
        XCTAssertEqual(browser.queuedExternalURLs, [u2])
        handlers[u1]?(u1, nil)
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(presented, [u1])
    }

    @MainActor
    func testMultiRangeUndoAtExactLineBreakCapValidatesAtomically() throws {
        let trailingBreaks = TesseraDocumentModel.maxLineBreaks - 2
        let rawBytes = Data("a\n\rb".utf8) + Data(repeating: 0x0A, count: trailingBreaks)
        let decoded = try TesseraCoreBridge.decode(data: rawBytes)
        XCTAssertEqual(decoded.eol, "LF")
        XCTAssertEqual(decoded.exceptions, [EolException(offset: 2, eol: "CR")])

        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("cap-batch-undo.txt")
        )
        doc.applyDecoded(decoded)
        let gen = doc.model.syncedLoadGeneration
        let epochBefore = doc.model.eolEpoch

        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: epochBefore,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = epochBefore
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Multi-range edit at the exact 500,000-break cap inserts +1 break at 0..<0 and removes 1 CR break at 2..<3.
        undoManager.beginUndoGrouping()
        let ranges = [NSValue(range: NSRange(location: 0, length: 0)), NSValue(range: NSRange(location: 2, length: 1))]
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextInRanges: ranges, replacementText: "\n"))
        undoManager.endUndoGrouping()

        let editedText = "\na\nb" + String(repeating: "\n", count: trailingBreaks)
        XCTAssertTrue(doc.model.text.utf8.elementsEqual(editedText.utf8))
        XCTAssertTrue((textView.text ?? "").utf8.elementsEqual(editedText.utf8))
        XCTAssertEqual(doc.model.exceptions, [])
        XCTAssertTrue(undoManager.canUndo)

        // Undo & Redo must validate all batch segments atomically without hitting an intermediate >500k cap failure.
        undoManager.undo()
        let originalText = "a\n\nb" + String(repeating: "\n", count: trailingBreaks)
        XCTAssertTrue(doc.model.text.utf8.elementsEqual(originalText.utf8))
        XCTAssertTrue((textView.text ?? "").utf8.elementsEqual(originalText.utf8))
        XCTAssertEqual(doc.model.exceptions, [EolException(offset: 2, eol: "CR")])
        XCTAssertTrue(undoManager.canRedo)

        undoManager.redo()
        XCTAssertTrue(doc.model.text.utf8.elementsEqual(editedText.utf8))
        XCTAssertTrue((textView.text ?? "").utf8.elementsEqual(editedText.utf8))
        XCTAssertEqual(doc.model.exceptions, [])
        XCTAssertTrue(undoManager.canUndo)
    }

    @MainActor
    func testReturnBeforeExistingLineBreakPlacesCaretOnNewBlankLine() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("return-caret.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("ab\ncd".utf8)))
        let gen = doc.model.syncedLoadGeneration
        let epochBefore = doc.model.eolEpoch

        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: epochBefore,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = epochBefore
        coordinator.syncedRevision = doc.model.revision
        let undoManager = try XCTUnwrap(textView.undoManager)
        undoManager.groupsByEvent = false
        undoManager.removeAllActions()

        // Pressing Return after `ab` in `ab\ncd` inserts a blank line and must land at index 3 (before trailing `\n`).
        textView.selectedRange = NSRange(location: 2, length: 0)
        undoManager.beginUndoGrouping()
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 2, length: 0), replacementText: "\n"))
        undoManager.endUndoGrouping()
        XCTAssertEqual(doc.model.text, "ab\n\ncd")
        XCTAssertEqual(textView.text, "ab\n\ncd")
        XCTAssertEqual(textView.selectedRange, NSRange(location: 3, length: 0))

        undoManager.undo()
        XCTAssertEqual(doc.model.text, "ab\ncd")
        XCTAssertEqual(textView.text, "ab\ncd")
        XCTAssertEqual(textView.selectedRange, NSRange(location: 2, length: 0))

        undoManager.redo()
        XCTAssertEqual(doc.model.text, "ab\n\ncd")
        XCTAssertEqual(textView.text, "ab\n\ncd")
        XCTAssertEqual(textView.selectedRange, NSRange(location: 3, length: 0))

        // Typing next character at current caret (fast path returns true) lands on the blank line rather than before `cd`.
        let nextRange = textView.selectedRange
        XCTAssertTrue(coordinator.textView(textView, shouldChangeTextIn: nextRange, replacementText: "x"))
        textView.textStorage.replaceCharacters(in: nextRange, with: "x")
        textView.selectedRange = NSRange(location: nextRange.location + 1, length: 0)
        coordinator.textViewDidChange(textView)
        XCTAssertEqual(doc.model.text, "ab\nx\ncd")
        XCTAssertEqual(textView.text, "ab\nx\ncd")
        XCTAssertEqual(textView.selectedRange, NSRange(location: 4, length: 0))
    }

    @MainActor
    func testHandleErrorPublishesBackgroundAutosaveFailureToModel() async throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("autosave-err.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("hello\n".utf8)))
        XCTAssertNil(doc.model.issue?.message)

        doc.handleError(TesseraCoreError.lossyEncoding("blocked"), userInteractionPermitted: false)
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(doc.model.issue?.message, "blocked")
        XCTAssertTrue(doc.model.issue?.kind == .lossy)
    }

    @MainActor
    func testBomlessUtf16PrependNonAsciiRequiresBomOrUtf8Conversion() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("bomless.txt")
        let seed = try TesseraCoreBridge.encode(text: "ab", encoding: "UTF-16 LE No BOM", eol: "LF")
        try seed.write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        doc.applyDecoded(try TesseraCoreBridge.decode(data: seed))
        XCTAssertEqual(doc.model.encoding, "UTF-16 LE No BOM")

        // Prepending `Ā` defeats Notepad++'s BOM-less UTF-16LE heuristic, so save refuses without BOM/UTF-8.
        XCTAssertTrue(doc.applyUtf16Edit(location: 0, length: 0, replacement: "Ā"))
        let refusedSnapshot = try doc.contents(forType: "public.plain-text")
        do {
            try doc.writeContents(refusedSnapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
            XCTFail("Expected BOM-less UTF-16 save with non-ASCII prefix to require BOM or UTF-8")
        } catch let error as TesseraCoreError {
            doc.handleError(error, userInteractionPermitted: false)
        }
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertTrue(doc.model.issue?.kind == .lossy)

        // Adding a BOM (`UTF-16 LE`) allows atomic save and lossless reopen.
        XCTAssertTrue(doc.updateEncoding("UTF-16 LE"))
        let bomSnapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(bomSnapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        let reopened = try TesseraCoreBridge.decode(data: Data(contentsOf: fileURL))
        XCTAssertEqual(reopened.encoding, "UTF-16 LE")
        XCTAssertEqual(reopened.text, "Āab")
        XCTAssertTrue(reopened.lossless)
    }

    @MainActor
    func testNormalizedNoOpCrlfPasteOverExistingBreakDoesNotDesyncUiKit() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("noop-crlf-paste.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("ab\r\ncd".utf8)))
        XCTAssertEqual(doc.model.eol, "CRLF")
        XCTAssertEqual(doc.model.text, "ab\ncd")
        let gen = doc.model.syncedLoadGeneration
        let epochBefore = doc.model.eolEpoch

        let representable = TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: epochBefore,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(
                    location: loc,
                    length: len,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(
                    location: loc,
                    replaceLength: repLen,
                    fragment: fragment,
                    exceptionDelta: delta,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(
                    segments: segments,
                    expectedLoadGeneration: expectedGen,
                    expectedEolEpoch: expectedEpoch
                )
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        )
        let coordinator = representable.makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = epochBefore
        coordinator.syncedRevision = doc.model.revision

        // Pasting `\r\n` over the existing selected `\n` at 2..<3 is a model no-op:
        // UIKit suppresses raw insertion and collapses selection past the pasted break.
        textView.selectedRange = NSRange(location: 2, length: 1)
        XCTAssertFalse(coordinator.textView(textView, shouldChangeTextIn: NSRange(location: 2, length: 1), replacementText: "\r\n"))
        XCTAssertEqual(textView.text, "ab\ncd")
        XCTAssertEqual(doc.model.text, "ab\ncd")
        XCTAssertEqual(textView.selectedRange, NSRange(location: 3, length: 0))

        // Subsequent edit right after `\n` (offset 3) stays synchronized between UIKit and model.
        let typingRange = textView.selectedRange
        XCTAssertTrue(coordinator.textView(textView, shouldChangeTextIn: typingRange, replacementText: "X"))
        textView.textStorage.replaceCharacters(in: typingRange, with: "X")
        coordinator.textViewDidChange(textView)
        XCTAssertEqual(textView.text, "ab\nXcd")
        XCTAssertEqual(doc.model.text, "ab\nXcd")
    }

    @MainActor
    func testExportCopyUtf8BomPreservesLeadingFeff() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("feff.txt")
        let doc = TesseraBoundDocument(fileURL: fileURL)
        doc.applyDecoded(DecodedDocument(
            text: "\u{FEFF}hello",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))

        let copyURL = dir.appendingPathComponent("feff-copy.txt")
        XCTAssertThrowsError(try doc.exportCopy(to: copyURL, convertToUtf8: true, allowLossy: false)) { error in
            guard case TesseraCoreError.lossyEncoding = error else {
                XCTFail("Expected lossyEncoding when BOM-less UTF-8 copy starts with U+FEFF, got \(error)")
                return
            }
        }
        try doc.exportCopy(to: copyURL, convertToUtf8: false, allowLossy: false, encodingOverride: "UTF-8 BOM")
        let reopened = try TesseraCoreBridge.decode(data: Data(contentsOf: copyURL))
        XCTAssertEqual(reopened.encoding, "UTF-8 BOM")
        XCTAssertEqual(reopened.text, "\u{FEFF}hello")
        XCTAssertTrue(reopened.lossless)
    }

    @MainActor
    func testDocumentInspectorSeparatesLossyLockFromReadOnly() {
        let stats = TextStats(lines: 1, words: 1, chars: 5, bytes: 5)
        let nonLossyReadOnly = DocumentInspectorView(
            encoding: .constant("UTF-8"),
            eol: .constant("LF"),
            stats: stats,
            text: "hello",
            exceptions: [],
            documentRevision: 1,
            hasMixedEols: false,
            isLossyLocked: false,
            isUnlockDisabled: true,
            isReadOnly: true,
            loadGeneration: 1,
            isBackgroundBusy: false,
            errorMessage: nil,
            wrapLines: .constant(true),
            showLineNumbers: .constant(true),
            fontScaleStep: .constant(0),
            onNormalizeEols: { false },
            onSaveUtf8Copy: {},
            onConfirmLossyOverwrite: { _ in false },
            runTransform: { _, _, _, _, _ in nil },
            onApplyTransform: { _, _, _ in .unchanged },
            onComplete: { _ in },
            onDismiss: {}
        )
        XCTAssertFalse(nonLossyReadOnly.showsByteProtectionSection)

        let lossyReadOnly = DocumentInspectorView(
            encoding: .constant("ISO-8859-1"),
            eol: .constant("LF"),
            stats: stats,
            text: "hello",
            exceptions: [],
            documentRevision: 1,
            hasMixedEols: false,
            isLossyLocked: true,
            isUnlockDisabled: false,
            isReadOnly: true,
            loadGeneration: 1,
            isBackgroundBusy: false,
            errorMessage: nil,
            wrapLines: .constant(true),
            showLineNumbers: .constant(true),
            fontScaleStep: .constant(0),
            onNormalizeEols: { false },
            onSaveUtf8Copy: {},
            onConfirmLossyOverwrite: { _ in false },
            runTransform: { _, _, _, _, _ in nil },
            onApplyTransform: { _, _, _ in .unchanged },
            onComplete: { _ in },
            onDismiss: {}
        )
        XCTAssertTrue(lossyReadOnly.showsByteProtectionSection)
    }

    func testMatchSnippetWindowsAroundTheMatchWithoutSplittingCharacters() {
        // A match in the middle of a long line keeps about sixty units on each side.
        let filler = String(repeating: "x", count: 500)
        let line = filler + "NEEDLE" + filler
        let mid = MatchSnippet.make(in: line, utf16Start: 500, utf16End: 506)
        XCTAssertEqual(mid, "…" + String(repeating: "x", count: 60) + "NEEDLE" + String(repeating: "x", count: 60) + "…")

        // At either end of the text there is nothing to elide.
        XCTAssertEqual(MatchSnippet.make(in: "NEEDLE tail", utf16Start: 0, utf16End: 6), "NEEDLE tail")
        XCTAssertEqual(MatchSnippet.make(in: "head NEEDLE", utf16Start: 5, utf16End: 11), "head NEEDLE")
        XCTAssertEqual(MatchSnippet.make(in: "", utf16Start: 0, utf16End: 0), "")
        XCTAssertEqual(MatchSnippet.make(in: "abc", utf16Start: 3, utf16End: 3), "abc")
        XCTAssertEqual(MatchSnippet.make(in: "abc", utf16Start: 9, utf16End: 12), "")

        // Context stays on the match's own line.
        let lines = "first line\nsecond NEEDLE here\nthird line"
        let start = (lines as NSString).range(of: "NEEDLE").location
        XCTAssertEqual(MatchSnippet.make(in: lines, utf16Start: start, utf16End: start + 6), "second NEEDLE here")

        // A window edge that lands inside a surrogate pair moves off it.
        let astral = String(repeating: "😀", count: 100) + "NEEDLE" + String(repeating: "😀", count: 100)
        let astralSnippet = MatchSnippet.make(in: astral, utf16Start: 200, utf16End: 206, context: 61)
        XCTAssertEqual(astralSnippet, "…" + String(repeating: "😀", count: 30) + "NEEDLE" + String(repeating: "😀", count: 30) + "…")
        XCTAssertFalse(astralSnippet.unicodeScalars.contains("\u{FFFD}"))

        // A grapheme built from several scalars (family emoji, flag, combining mark) is kept whole or dropped whole.
        for cluster in ["👨‍👩‍👧‍👦", "🇧🇷", "e\u{0301}"] {
            let width = cluster.utf16.count
            let text = String(repeating: cluster, count: 40) + "NEEDLE" + String(repeating: cluster, count: 40)
            let needle = 40 * width
            for context in 1...(width * 3) {
                let snippet = MatchSnippet.make(in: text, utf16Start: needle, utf16End: needle + 6, context: context)
                let whole = context / width
                let expected = "…" + String(repeating: cluster, count: whole) + "NEEDLE"
                    + String(repeating: cluster, count: whole) + "…"
                XCTAssertEqual(snippet, expected, "cluster \(cluster) context \(context)")
            }
        }

        // A match that begins inside a grapheme shows the whole grapheme rather than half of it.
        let combining = "abce\u{0301}def"
        XCTAssertEqual(MatchSnippet.make(in: combining, utf16Start: 4, utf16End: 5, context: 0), "…e\u{0301}…")

        // A very long match is cut, and so is a line of several megabytes.
        let huge = String(repeating: "ab", count: 2_000_000) + "NEEDLE" + String(repeating: "cd", count: 2_000_000)
        let hugeSnippet = MatchSnippet.make(in: huge, utf16Start: 4_000_000, utf16End: 4_000_006)
        XCTAssertEqual(hugeSnippet.utf16.count, 60 + 6 + 60 + 2)
        XCTAssertTrue(hugeSnippet.contains("NEEDLE"))
        let wholeLine = MatchSnippet.make(in: huge, utf16Start: 0, utf16End: (huge as NSString).length)
        XCTAssertEqual(wholeLine, String(repeating: "ab", count: 60) + "…")
    }

    @MainActor
    func testTextViewComparesTextOnlyWhenRevisionMovesOrAnEditBypassedTheModel() throws {
        let doc = TesseraBoundDocument(
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("revision-guard.txt")
        )
        doc.applyDecoded(try TesseraCoreBridge.decode(data: Data("alpha\nbeta\n".utf8)))
        let gen = doc.model.syncedLoadGeneration
        func makeRepresentable() -> TesseraTextView { TesseraTextView(
            text: doc.model.text,
            revision: doc.model.revision,
            loadGeneration: gen,
            eolEpoch: doc.model.eolEpoch,
            latestBulkEdit: doc.model.latestBulkEdit,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { ranges, rep, preserveBreaks, expectedGen in
                doc.applyMultiRangeCanvasEdit(
                    ranges: ranges,
                    replacement: rep,
                    preserveBreaks: preserveBreaks,
                    expectedLoadGeneration: expectedGen
                )
            },
            onApplyCanvasEdit: { loc, len, rep, preserveBreaks, expectedGen in
                doc.applyCanvasEdit(location: loc, length: len, replacement: rep, preserveBreaks: preserveBreaks, expectedLoadGeneration: expectedGen)
            },
            onApplyUndoDelta: { loc, repLen, fragment, delta, expectedGen, expectedEpoch in
                doc.applyUndoDelta(location: loc, replaceLength: repLen, fragment: fragment, exceptionDelta: delta, expectedLoadGeneration: expectedGen, expectedEolEpoch: expectedEpoch)
            },
            onApplyBatchUndoDelta: { segments, expectedGen, expectedEpoch in
                doc.applyBatchUndoDelta(segments: segments, expectedLoadGeneration: expectedGen, expectedEolEpoch: expectedEpoch)
            },
            onConsumeBulkEdit: { doc.clearBulkEditIfMatching($0) },
            onFallbackTextChange: { updated, expectedGen in
                _ = doc.updateText(updated, expectedLoadGeneration: expectedGen)
            }
        ) }
        let coordinator = makeRepresentable().makeCoordinator()
        let textView = UITextView()
        textView.text = doc.model.text
        textView.delegate = coordinator
        coordinator.textView = textView
        coordinator.syncedLoadGeneration = gen
        coordinator.syncedEolEpoch = doc.model.eolEpoch
        coordinator.syncedRevision = doc.model.revision

        // Cursor moves re-run the update with the same revision: the text is neither walked nor rewritten.
        textView.text = "left alone"
        XCTAssertFalse(coordinator.reconcileTextIfNeeded(on: textView, text: doc.model.text, revision: doc.model.revision))
        XCTAssertEqual(textView.text, "left alone")

        // A model edit made outside the view moves the revision and is mirrored, selection clamped.
        textView.selectedRange = NSRange(location: 10, length: 0)
        XCTAssertTrue(doc.updateText("alpha\n", expectedLoadGeneration: gen))
        XCTAssertTrue(coordinator.reconcileTextIfNeeded(on: textView, text: doc.model.text, revision: doc.model.revision))
        XCTAssertEqual(textView.text, "alpha\n")
        XCTAssertEqual(textView.selectedRange, NSRange(location: 6, length: 0))
        XCTAssertFalse(coordinator.reconcileTextIfNeeded(on: textView, text: doc.model.text, revision: doc.model.revision))

        // An edit the model refuses leaves the revision where it was; the view must still be put back.
        let revisionBeforeRefusal = doc.model.revision
        doc.model.isClosing = true
        textView.text = "alpha\ntyped while closing"
        coordinator.textViewDidChange(textView)
        XCTAssertEqual(doc.model.revision, revisionBeforeRefusal)
        XCTAssertEqual(doc.model.text, "alpha\n")
        XCTAssertTrue(coordinator.reconcileTextIfNeeded(on: textView, text: doc.model.text, revision: doc.model.revision))
        XCTAssertEqual(textView.text, "alpha\n")
        doc.model.isClosing = false

        // A bulk edit is applied once: a view that already shows it leaves it alone.
        XCTAssertTrue(doc.model.applyTextAndExceptions(text: "Xalpha\n", exceptions: [], recordBulkActionName: "Sort"))
        let edit = try XCTUnwrap(doc.model.latestBulkEdit)
        coordinator.parent = makeRepresentable()
        textView.text = doc.model.text
        coordinator.syncedRevision = doc.model.revision
        XCTAssertFalse(coordinator.applyPendingBulkEditIfNeeded(on: textView, bulkEdit: edit))
        XCTAssertEqual(textView.text, "Xalpha\n")

        // A view more than one revision behind takes the whole text, not an edit made on another one.
        textView.text = "older"
        coordinator.syncedRevision = doc.model.revision - 2
        XCTAssertFalse(coordinator.applyPendingBulkEditIfNeeded(on: textView, bulkEdit: edit))
        XCTAssertTrue(coordinator.reconcileTextIfNeeded(on: textView, text: doc.model.text, revision: doc.model.revision))
        XCTAssertEqual(textView.text, "Xalpha\n")
    }

    @MainActor
    private func makeEmptyRepresentable(text: String = "") -> TesseraTextView {
        TesseraTextView(
            text: text,
            revision: 0,
            loadGeneration: 0,
            eolEpoch: 0,
            latestBulkEdit: nil,
            wrapLines: true,
            isEditable: true,
            onApplyMultiRangeEdit: { _, _, _, _ in .rejected },
            onApplyCanvasEdit: { _, _, _, _, _ in .rejected },
            onApplyUndoDelta: { _, _, _, _, _, _ in nil },
            onApplyBatchUndoDelta: { _, _, _ in nil },
            onConsumeBulkEdit: { _ in },
            onFallbackTextChange: { _, _ in }
        )
    }

    @MainActor
    func testFindAndGoToLineUpdateTheShownCursorLine() async throws {
        final class Requests: ObservableObject {
            @Published var scroll: TextRangeScrollRequest?
        }
        final class Shown { var line = 0 }
        struct Host: View {
            @ObservedObject var requests: Requests
            let shown: Shown
            let base: TesseraTextView
            @State private var cursorLine = 1

            var body: some View {
                shown.line = cursorLine
                var editor = base
                editor.scrollToRangeRequest = requests.scroll
                editor.onCursorChange = { line, _ in cursorLine = line }
                return VStack {
                    editor
                    Text("\(cursorLine)")
                }
            }
        }

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let requests = Requests()
        let shown = Shown()
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: Host(
            requests: requests, shown: shown, base: makeEmptyRepresentable(text: "one\ntwo\nthree\nfour")
        ))
        window.isHidden = false
        defer { window.isHidden = true }

        func waitForLine(_ line: Int) async throws {
            let deadline = ContinuousClock.now + .seconds(3)
            while shown.line != line && ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(20))
            }
            XCTAssertEqual(shown.line, line)
        }
        // "two" is on line 2 and "three" on line 3, as Find and Go to Line request them.
        try await Task.sleep(for: .milliseconds(200))
        requests.scroll = TextRangeScrollRequest(id: 1, range: NSRange(location: 4, length: 3))
        try await waitForLine(2)
        requests.scroll = TextRangeScrollRequest(id: 2, range: NSRange(location: 8, length: 5))
        try await waitForLine(3)
    }

    @MainActor
    func testABannerNeverCoversTheCaretAndLeavesOtherTextStill() throws {
        final class EditingTextView: UITextView {
            var editing = true
            override var isFirstResponder: Bool { editing }
        }
        let coordinator = TesseraTextView.Coordinator(parent: makeEmptyRepresentable())
        let view = EditingTextView(frame: CGRect(x: 0, y: 0, width: 320, height: 480))
        view.text = String(repeating: "line\n", count: 200)
        view.layoutIfNeeded()

        // The caret is on the first line, where the banner lands: the text moves clear of it.
        view.selectedRange = NSRange(location: 0, length: 0)
        view.contentOffset = .zero
        coordinator.applyTopOverlayInset(60, to: view)
        let caret = view.caretRect(for: try XCTUnwrap(view.selectedTextRange).start)
        XCTAssertGreaterThanOrEqual(caret.minY - view.contentOffset.y, 60)

        // Once the banner goes, the space stays until editing ends, so nothing jumps.
        let resting = view.contentOffset
        coordinator.applyTopOverlayInset(0, to: view)
        XCTAssertEqual(view.contentOffset, resting)
        view.editing = false
        coordinator.textViewDidEndEditing(view)
        XCTAssertEqual(view.contentInset.top, 0)

        // The caret is well below the banner: the text does not move.
        view.editing = true
        view.selectedRange = NSRange(location: 60, length: 0)
        view.contentOffset = .zero
        coordinator.applyTopOverlayInset(60, to: view)
        XCTAssertEqual(view.contentOffset, .zero)
    }

    @MainActor
    func testExportPresentationFailureCleansUpPendingExportAndTempDir() throws {
        let exportDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("tessera-export-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: exportDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: exportDir) }

        let dummyURL = exportDir.appendingPathComponent("sample.txt")
        try Data("sample\n".utf8).write(to: dummyURL)

        let browser = TesseraDocumentBrowserController(forOpening: nil)
        let picker = UIDocumentPickerViewController(forExporting: [dummyURL], asCopy: true)
        browser.tryPresentExportPickerForTesting(picker, exportDir: exportDir)

        XCTAssertFalse(browser.hasPendingExport)
        XCTAssertFalse(FileManager.default.fileExists(atPath: exportDir.path))
    }
}
