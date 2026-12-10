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

    func testLossyDecodeRefusesOverwrite() throws {
        var doc = TesseraTextDocument(
            text: "bad\u{FFFD}byte",
            encoding: "Windows-1252",
            eol: "LF",
            lossless: false
        )
        XCTAssertThrowsError(try doc.encodeForWrite())
        doc.convertToUtf8()
        XCTAssertTrue(doc.lossless)
        XCTAssertEqual(doc.encoding, "UTF-8")
        XCTAssertEqual(try doc.encodeForWrite(), Data("bad\u{FFFD}byte".utf8))
    }
}
