import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// Load, EOL, save, encoding-menu, reload, quit and open-routing behavior.
///
/// Each test names the rule it proves and the fix it belongs to; every one fails if that rule breaks.
@MainActor
struct EncodingTests {
	init() {
		// The engine's Cocoa view asks AppKit for cursors while it initialises.
		_ = NSApplication.shared
	}

	// MARK: - Helpers

	private static func data(_ bytes: [UInt8]) -> Data {
		Data(bytes)
	}

	private static func data(_ string: String) -> Data {
		Data(string.utf8)
	}

	private func load(
		_ bytes: Data, detectsEncoding: Bool = true, defaultCodePage: Int = 1252,
		forcedCodePage: Int = -1
	) throws -> NPCLoadResult {
		let options = NPCLoadOptions()
		options.detectsEncoding = detectsEncoding
		options.defaultCodePage = defaultCodePage
		options.forcedCodePage = forcedCodePage
		return try NPCEncoding.loadBytes(bytes, options: options)
	}

	private func loadOptions(detectsEncoding: Bool = true, defaultCodePage: Int = 1252) -> NPCLoadOptions {
		let options = NPCLoadOptions()
		options.detectsEncoding = detectsEncoding
		options.defaultCodePage = defaultCodePage
		return options
	}

	/// One store per test: it owns the buffers and their Scintilla documents, as the app's store does.
	private func makeStore() throws -> BufferStore {
		try #require(BufferStore(modelsDirectory: TestSupport.modelsDirectory))
	}

	/// A private directory per test, removed afterwards.
	private func makeTemporaryDirectory() throws -> URL {
		let url = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraTests-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
		return url
	}

	private func write(_ bytes: Data, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try bytes.write(to: url)
		return url
	}

	private func prompting(
		saveCurrentModification: Bool = false, loseUndoAbility: Bool = false,
		reloadLosingChanges: Bool = false, save: @escaping (Buffer) async throws -> Bool = { _ in false }
	) -> BufferPrompts {
		BufferPrompts(
			saveCurrentModification: { saveCurrentModification },
			loseUndoAbility: { loseUndoAbility },
			reloadLosingChanges: { reloadLosingChanges },
			save: save)
	}

	// MARK: - ENC-SYS-1: the UTF-8 system code page (fix 1)

	@Test func bytesThatAreNotUTF8AreConvertedFromTheDefaultCodePage() throws {
		// "café" in Windows-1252: no BOM, not valid UTF-8, detection off. ENC-SYS-1: the document is
		// UTF-8 and the buffer keeps the code page the bytes were converted from
		// (Buffer.cpp:2333-2339).
		let bytes = Self.data([0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A])
		let result = try load(bytes, detectsEncoding: false)

		#expect(result.detectedUniMode == UniMode.ansi.facadeValue)
		#expect(result.codePage == 1252)
		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.documentBytes == Self.data("café\r\n"))
		#expect(result.eol == .windows)
	}

	@Test func theDefaultCodePageIsWhatConvertsTheBytes() throws {
		// The same fixture read as Windows-1251: the caller's default code page decides, so a
		// Japanese or Cyrillic macOS user gets their own legacy files right (ENC-SYS-1).
		let bytes = Self.data([0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2])  // "Привет" in 1251
		let result = try load(bytes, detectsEncoding: false, defaultCodePage: 1251)

		#expect(result.codePage == 1251)
		#expect(result.documentBytes == Self.data("Привет"))
	}

	@Test func pureASCIIGetsCodePage65001AndResolvesToUTF8() throws {
		let result = try load(Self.data("plain ASCII text\n"))

		// Utf8_16.cpp:45-135 answers ascii7bits; Buffer.cpp:2321-2322 sets the system code page
		// (65001), and resolveLoadedEncoding turns 65001 into UTF-8 without BOM.
		#expect(result.detectedUniMode == UniMode.ascii7Bit.facadeValue)
		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.codePage == -1)
	}

	@Test func noLoadProducesARawANSIDocument() throws {
		// The model has no raw ANSI document left: every document is UTF-8 (ADR 0006).
		let fixtures: [Data] = [
			Self.data([0x63, 0x61, 0x66, 0xE9]),
			Self.data([0x00, 0x68, 0x00, 0x65]),
			Self.data([0x93, 0xFA, 0x96, 0x7B]),
			Self.data("plain ASCII"),
		]
		for fixture in fixtures {
			let result = try load(fixture, detectsEncoding: false)
			#expect(!(result.uniMode == UniMode.ansi.facadeValue && result.codePage == -1))
		}
	}

	@Test func emptyFileIsUTF8() throws {
		let result = try load(Data())

		// Buffer.cpp:2205: an empty file is UTF-8 in the UTF-8 system mode.
		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.codePage == -1)
		#expect(result.documentBytes.isEmpty)
		#expect(result.eol == .unknown)
	}

	@Test(
		arguments: [
			("cs", 1250), ("hu", 1250), ("pl", 1250), ("ro", 1250), ("hr", 1250), ("sk", 1250),
			("sl", 1250), ("sq", 1250), ("bs", 1250), ("sr-Latn", 1250),
			("ru", 1251), ("uk", 1251), ("be", 1251), ("bg", 1251), ("mk", 1251), ("sr-Cyrl", 1251),
			("kk", 1251), ("ky", 1251), ("tt", 1251), ("mn", 1251),
			("el", 1253), ("tr", 1254), ("az", 1254), ("he", 1255), ("ar", 1256), ("fa", 1256),
			("ur", 1256), ("et", 1257), ("lv", 1257), ("lt", 1257), ("vi", 1258), ("th", 874),
			("ja", 932), ("zh-Hans", 936), ("ko", 949), ("zh-Hant", 950), ("en", 1252),
		])
	func defaultCodePageTableRow(language: String, codePage: Int) {
		// Every row of the ENC-SYS-1 table.
		#expect(DefaultCodePage.codePage(forLanguageIdentifier: language) == codePage)
	}

	@Test(arguments: [
		("pt-BR", 1252), ("en-US", 1252), ("ja-JP", 932), ("zh-Hans-CN", 936),
		("zh-Hant-TW", 950), ("sr-Latn-RS", 1250), ("sr-Cyrl-RS", 1251), ("ko-KR", 949),
		("ja_JP", 932), ("eo", 1252), ("", 1252),
	])
	func defaultCodePageForMacOSLanguageIdentifiers(identifier: String, codePage: Int) {
		// Real Locale identifiers carry region and script subtags; the script wins, then the language,
		// and the spec's last row is the fallback.
		#expect(DefaultCodePage.codePage(forLanguageIdentifier: identifier) == codePage)
	}

	@Test func unknownCodePageIsAnError() throws {
		// ENC-CP-1: every one of the Encoding menu's 46 code pages converts from the generated
		// tables; a code page that is not one of them is an error, never a substitute table.
		#expect(throws: (any Error).self) {
			try load(Self.data("abc"), detectsEncoding: false, forcedCodePage: 999)
		}
	}

	// MARK: - ENC-LOAD-1: BOM, detection, blocks

	@Test func utf8BOMDecodesToUTF8WithBOM() throws {
		let bytes = Self.data([0xEF, 0xBB, 0xBF]) + Self.data("héllo")
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.utf8.facadeValue)
		#expect(result.uniMode == UniMode.utf8.facadeValue)
		#expect(result.codePage == -1)
		#expect(result.hasBOM)
		#expect(result.documentBytes == Self.data("héllo"))
	}

	@Test func utf16BEBOMDecodesToUTF8() throws {
		let bytes = Self.data([0xFE, 0xFF, 0x00, 0x61, 0x00, 0x62])
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.utf16BE.facadeValue)
		#expect(result.hasBOM)
		#expect(result.documentBytes == Self.data("ab"))
	}

	@Test func utf16LEBOMDecodesToUTF8() throws {
		let bytes = Self.data([0xFF, 0xFE, 0x61, 0x00, 0x62, 0x00])
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.utf16LE.facadeValue)
		#expect(result.documentBytes == Self.data("ab"))
	}

	@Test func utf16LEWithoutBOMIsDetected() throws {
		let bytes = Self.data([0x68, 0x00, 0x65, 0x00, 0x6C, 0x00, 0x6C, 0x00, 0x6F, 0x00])
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.utf16LENoBOM.facadeValue)
		#expect(result.documentBytes == Self.data("hello"))
	}

	@Test func utf16BEWithoutBOMIsNotDetectedAndBecomesTheDefaultCodePage() throws {
		// Utf8_16.cpp:255-261 never detects big-endian UTF-16 without a BOM, so these bytes are text
		// in the default code page (ENC-SYS-1) — not raw bytes.
		let bytes = Self.data([0x00, 0x68, 0x00, 0x65, 0x00, 0x6C])
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.ansi.facadeValue)
		#expect(result.codePage == 1252)
		// NUL and ASCII bytes mean the same in 1252 and UTF-8, so the document is those bytes; what
		// matters is that the buffer records the code page that will save them back.
		#expect(result.documentBytes == bytes)
	}

	@Test func validUTF8IsDetectedAsUTF8() throws {
		let bytes = Self.data("héllo — 日本語\n")
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.codePage == -1)
		#expect(result.documentBytes == bytes)
	}

	@Test func nulByteMakesUTF8NotUTF8() throws {
		// Utf8_16.cpp:55-60: a NUL means "not UTF-8", so the bytes are the default code page's.
		let bytes = Self.data([0x61, 0x00, 0x62])
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.ansi.facadeValue)
		#expect(result.codePage == 1252)
	}

	@Test func shiftJISIsDetectedAsCodePage932AndConvertedToUTF8() throws {
		// "これは日本語のテキストです。文字コードの判定をテストしています。" as Shift-JIS, produced by
		// `iconv -f UTF-8 -t SHIFT-JIS`, so the fixture is Windows' encoding and not ours.
		let bytes = Self.data([
			0x82, 0xB1, 0x82, 0xEA, 0x82, 0xCD, 0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x82, 0xCC, 0x83,
			0x65, 0x83, 0x4C, 0x83, 0x58, 0x83, 0x67, 0x82, 0xC5, 0x82, 0xB7, 0x81, 0x42, 0x95, 0xB6,
			0x8E, 0x9A, 0x83, 0x52, 0x81, 0x5B, 0x83, 0x68, 0x82, 0xCC, 0x94, 0xBB, 0x92, 0xE8, 0x82,
			0xF0, 0x83, 0x65, 0x83, 0x58, 0x83, 0x67, 0x82, 0xB5, 0x82, 0xC4, 0x82, 0xA2, 0x82, 0xDC,
			0x82, 0xB7, 0x81, 0x42,
		])
		#expect(NPCEncoding.detectedCharsetName(forBytes: bytes) == "Shift_JIS")

		let result = try load(bytes, detectsEncoding: true)

		#expect(result.codePage == 932)
		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.documentBytes == Self.data("これは日本語のテキストです。文字コードの判定をテストしています。"))
	}

	@Test func tis620DetectionIsIgnored() throws {
		// detectCodepage ignores a TIS-620 answer because uchardet confuses UTF-8 with it
		// (Buffer.cpp:1942-1944). The bytes must really be guessed as TIS-620, otherwise the test
		// proves nothing.
		let bytes = Self.data([
			0xA1, 0xC3, 0xD1, 0xC8, 0xD4, 0xB4, 0xD5, 0x20, 0xCA, 0xD2, 0xC7, 0xD1, 0xC2, 0x20, 0xA1,
			0xC3, 0xD1, 0xC8, 0xB7, 0xD5, 0xE8, 0x20, 0xE0, 0xC3, 0xD2, 0xB7, 0xD3, 0xA1,
		])
		#expect(NPCEncoding.detectedCharsetName(forBytes: bytes) == "TIS-620")

		let result = try load(bytes, detectsEncoding: true)

		#expect(result.codePage != 874)
	}

	@Test func fourByteUTF8CharacterSplitAcrossTheBlockBoundaryStaysIntact() throws {
		// blockSize is 128 * 1024 + 4 (Buffer.cpp:56). The character's first byte is the last byte of
		// the first block: BOM, [131073 'a'], 😀, tail. The BOM is what makes the file UTF-8: without
		// it a first block that ends inside a character answers "8 bits" (Utf8_16.cpp:80-84) and the
		// bytes are the default code page's, which is upstream behaviour too.
		let emoji = "😀"
		var bytes = Self.data([0xEF, 0xBB, 0xBF])
		bytes.append(Data(repeating: 0x61, count: 131_073))
		bytes.append(Self.data(emoji))
		bytes.append(Self.data("tail"))
		let result = try load(bytes)

		#expect(result.uniMode == UniMode.utf8.facadeValue)
		#expect(result.documentBytes == bytes.dropFirst(3))
		#expect(String(decoding: result.documentBytes, as: UTF8.self).hasSuffix("\(emoji)tail"))
	}

	@Test(arguments: [1252, 932])
	func utf8FileWhoseFirstBlockEndsInsideACharacterIsUTF8(defaultCodePage: Int) throws {
		// ENC-EX-5: 131,075 `a` then 😀 touches the 131,076-byte block boundary with the character's
		// first byte only. Utf8_16 judges that cut sequence invalid and would load the file as the
		// default code page; with a DBCS default the next save would rewrite its bytes.
		var bytes = Data(repeating: 0x61, count: 131_075)
		bytes.append(Self.data("😀\n"))
		#expect(bytes.count == 131_080)

		let result = try load(bytes, detectsEncoding: true, defaultCodePage: defaultCodePage)

		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.codePage == -1)
		#expect(result.documentBytes == bytes)

		let written = try NPCEncoding.fileBytes(
			forDocument: result.documentBytes, uniMode: result.uniMode, codePage: result.codePage)
		#expect(written == bytes)
	}

	@Test func aGenuinelyInvalidByteInBlockOneStillLoadsAsTheCodePage() throws {
		// ENC-EX-5 covers a sequence the *boundary* cut, not an invalid byte: 0xFF at the end of
		// block one is judged as upstream judges it, so the file is the default code page's text.
		var bytes = Data(repeating: 0x61, count: 131_075)
		bytes.append(0xFF)

		let result = try load(bytes, detectsEncoding: false, defaultCodePage: 1252)

		// Loaded as Windows-1252 text: 0xFF is 'ÿ' there, so the document is the file's bytes with
		// that one character widened to UTF-8.
		#expect(result.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(result.codePage == 1252)
		#expect(
			result.documentBytes
				== Data(repeating: 0x61, count: 131_075) + Self.data("ÿ"))
	}

	@Test func anInvalidDefaultCodePageIsAnError() throws {
		// -1 and 65001 have no table: a file that needs the default would load as garbage or as an
		// empty document, so the load refuses instead.
		for defaultCodePage in [-1, 65001, 0, 999] {
			#expect(throws: (any Error).self, "default code page \(defaultCodePage)") {
				try load(Self.data([0x63, 0x61, 0x66, 0xE9]), detectsEncoding: false,
						 defaultCodePage: defaultCodePage)
			}
		}
	}

	@Test(arguments: [8, 99, -1])
	func anOutOfRangeUniModeIsAnError(uncheckedMode: Int) throws {
		// A save with a mode Utf8_16 does not know writes nothing (Utf8_16.cpp:379, 429-433); the
		// façade must report that rather than hand back empty data, which would blank the file.
		var caught: (any Error)?
		do {
			_ = try NPCEncoding.fileBytes(
				forDocument: Self.data("text\n"), uniMode: rawUniMode(uncheckedMode), codePage: -1)
		} catch {
			caught = error
		}
		let error = try #require(caught as NSError?)
		#expect(!error.localizedDescription.isEmpty)
	}

	private func rawUniMode(_ value: Int) -> NPCUniMode {
		NPCUniMode(rawValue: value) ?? unsafeBitCast(value, to: NPCUniMode.self)
	}

	@Test func utf16SurrogatePairSplitAtTheRealBlockBoundaryDecodesIntact() throws {
		// The high surrogate must be the last unit of the first block: 65 536 'a' (131 072 bytes)
		// follow the 2-byte BOM, so the pair's first unit sits at file bytes 131 074-131 075 — the end
		// of block one (131 076 bytes) — and its second unit opens block two.
		let head = String(repeating: "a", count: 65_536)
		let text = head + "😀\n"
		var bytes = Self.data([0xFF, 0xFE])
		bytes.append(Self.data(text).withUTF16LE())
		#expect(bytes.count > 131_076)
		let result = try load(bytes)

		#expect(result.detectedUniMode == UniMode.utf16LE.facadeValue)
		#expect(result.documentBytes == Self.data(text))
	}

	@Test func dbcsCharacterSplitAtTheBlockBoundaryDecodesIntact() throws {
		// A Shift-JIS lead byte at 131 075 and its trail byte at 131 076: the carry is the incomplete
		// multibyte character (Buffer.cpp:2349-2355, ENC-EX-1 for the well-formed case).
		var bytes = Data(repeating: 0x61, count: 131_075)
		bytes.append(Self.data([0x93, 0xFA]))  // 日
		let result = try load(bytes, detectsEncoding: false, forcedCodePage: 932)

		#expect(result.codePage == 932)
		#expect(result.documentBytes == Data(repeating: 0x61, count: 131_075) + Self.data("日"))
	}

	// MARK: - ENC-EX-1: end of file inside a character (fix 7)

	@Test func trailingIncompleteDBCSCharacterIsConvertedLeniently() throws {
		// 61 62 82 in Shift-JIS: "ab" plus a lead byte nobody can complete. ENC-EX-1: it becomes
		// exactly one CPINFO default unit, U+30FB (Katakana middle dot) for 932, not two and not
		// nothing.
		let bytes = Self.data([0x61, 0x62, 0x82])
		let result = try load(bytes, detectsEncoding: false, forcedCodePage: 932)

		#expect(result.documentBytes == Self.data("ab\u{30FB}"))
	}

	@Test func lenientConversionDoesNotConvertTheCarriedTailTwice() throws {
		// UTF-8 source, target 1252: "a", a byte no sequence accepts, and an incomplete 3-byte
		// sequence. The strict prefix fails, so the lenient pass must stop before the two bytes the
		// caller carries over — otherwise those two are converted twice.
		let bytes = Self.data([0x61, 0xFF, 0xE3, 0x81])
		let converted = try DocumentIO.bytes(fromDocumentBytes: bytes, codePage: 1252)

		// "a", one replacement for 0xFF, and two for the dangling E3 81 that the end-of-file pass
		// converts once (ENC-EX-1). Converting the tail in the lenient pass as well would give five.
		#expect(converted == Self.data("a???"))
	}

	// MARK: - ENC-CP-1: byte counts (fix 8/Fix 9)

	@Test(arguments: [255, 256, 257, 512])
	func codePageConversionHandlesLargeCharacterCounts(characters: Int) throws {
		// CFStringGetBytes answers with a byte count; narrowing it into a Boolean made 256 and 512
		// characters convert to nothing (the document saved as an empty file).
		let text = String(repeating: "a", count: characters)
		let bytes = try DocumentIO.bytes(
			fromDocumentBytes: Self.data(text), codePage: 1252)
		#expect(bytes.count == characters)

		let loaded = try load(bytes, detectsEncoding: false, forcedCodePage: 1252)
		#expect(loaded.documentBytes.count == characters)

		let saved = try DocumentIO.fileBytes(
			documentBytes: loaded.documentBytes, uniMode: .utf8NoBOM, codePage: 1252)
		#expect(saved == bytes)
	}

	@Test func conversionErrorsCarryAnErrorObject() throws {
		// A nil return without an NSError leaves the caller with nothing to report.
		var caught: (any Error)?
		do {
			_ = try NPCEncoding.bytes(fromDocumentBytes: Self.data("abc"), codePage: 999)
		} catch {
			caught = error
		}
		let error = try #require(caught as NSError?)
		#expect(!error.localizedDescription.isEmpty)
	}

	// MARK: - EOL (ENC-EOL-1)

	@Test func firstLineBreakDecidesTheEOLType() throws {
		#expect(try load(Self.data("a\r\nb\nc\r")).eol == .windows)
		#expect(try load(Self.data("a\nb\r\nc")).eol == .unix)
		#expect(try load(Self.data("a\rb\r\nc")).eol == .mac)
		#expect(try load(Self.data("no break at all")).eol == .unknown)
	}

	@Test func mixedLineBreaksKeepTheirBytes() throws {
		let bytes = Self.data("windows\r\nunix\nmac\rend")
		let result = try load(bytes)

		#expect(result.eol == .windows)
		#expect(result.documentBytes == bytes)
	}

	@Test func eolIsDetectedOnConvertedBytesForUnicodeFiles() throws {
		let text = "a\r\nb\n"
		let result = try load(Self.data(text).withUTF16LE())

		#expect(result.detectedUniMode == UniMode.utf16LENoBOM.facadeValue)
		#expect(result.eol == .windows)
	}

	@Test func enterInsertsTheBuffersEOLBreak() throws {
		let store = try makeStore()
		// Fix 4: Scintilla's EOL mode follows the buffer — on creation and after an EOL conversion —
		// so Enter writes the file's own break instead of macOS's default LF.
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("one\r\ntwo\r\n"), to: "crlf.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		#expect(editorEOLMode(of: buffer) == EOLType.windows.scintillaEOLMode)
		buffer.editor.send(Sci.SCI_DOCUMENTEND)
		#expect(buffer.editor.send(Sci.SCI_NEWLINE) >= 0)
		try buffer.save()
		#expect(try Data(contentsOf: url) == Self.data("one\r\ntwo\r\n\r\n"))

		// Convert to Unix: the next Enter must insert LF, not the file's old CR LF.
		buffer.convertEOL(to: .unix)
		#expect(editorEOLMode(of: buffer) == EOLType.unix.scintillaEOLMode)
		buffer.editor.send(Sci.SCI_DOCUMENTEND)
		#expect(buffer.editor.send(Sci.SCI_NEWLINE) >= 0)
		try buffer.save()
		let unix = try Data(contentsOf: url)
		#expect(unix == Self.data("one\ntwo\n\n\n"))
		#expect(!unix.contains(0x0D))
	}

	private func editorEOLMode(of buffer: Buffer) -> Int {
		buffer.editor.send(Sci.SCI_GETEOLMODE)
	}

	// MARK: - ENC-SAVE-1: byte-exact round trips

	private struct RoundTripCase: Sendable {
		let name: String
		let file: Data
		let document: Data
		let codePage: Int
		let mode: UniMode
	}

	nonisolated private static func roundTripCases() -> [RoundTripCase] {
		let ascii = Data("line one\r\nline two\r\n".utf8)
		let accented = Data("héllo\r\nwörld\r\n".utf8)
		return [
			RoundTripCase(
				name: "ascii7Bit", file: ascii, document: ascii, codePage: -1, mode: .utf8NoBOM),
			// "café" in Windows-1252: converted to UTF-8 on load, back to 1252 on save.
			RoundTripCase(
				name: "windows1252", file: Data([0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A]),
				document: Data("café\r\n".utf8), codePage: 1252, mode: .utf8NoBOM),
			RoundTripCase(
				name: "utf8", file: Data([0xEF, 0xBB, 0xBF]) + accented, document: accented,
				codePage: -1, mode: .utf8),
			RoundTripCase(
				name: "utf8NoBOM", file: accented, document: accented, codePage: -1,
				mode: .utf8NoBOM),
			RoundTripCase(
				name: "utf16BE", file: Data([0xFE, 0xFF]) + accented.withUTF16BE(),
				document: accented, codePage: -1, mode: .utf16BE),
			RoundTripCase(
				name: "utf16LE", file: Data([0xFF, 0xFE]) + accented.withUTF16LE(),
				document: accented, codePage: -1, mode: .utf16LE),
			RoundTripCase(
				name: "utf16LENoBOM", file: ascii.withUTF16LE(), document: ascii, codePage: -1,
				mode: .utf16LENoBOM),
		]
	}

	@Test(arguments: roundTripCases())
	private func saveRoundTripsExactly(testCase: RoundTripCase) throws {
		let loaded = try load(testCase.file, detectsEncoding: false)
		#expect(loaded.documentBytes == testCase.document)
		#expect(loaded.codePage == testCase.codePage)

		let written = try NPCEncoding.fileBytes(
			forDocument: testCase.document, uniMode: testCase.mode.facadeValue,
			codePage: testCase.codePage)
		#expect(written == testCase.file)
	}

	@Test(arguments: [
		(codePage: 1252, text: "café", bytes: [0x63, 0x61, 0x66, 0xE9]),
		(codePage: 1251, text: "Привет", bytes: [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]),
		(codePage: 932, text: "日本語", bytes: [0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA]),
		(codePage: 936, text: "中文", bytes: [0xD6, 0xD0, 0xCE, 0xC4]),
		(codePage: 949, text: "한국", bytes: [0xC7, 0xD1, 0xB1, 0xB9]),
		(codePage: 950, text: "中文", bytes: [0xA4, 0xA4, 0xA4, 0xE5]),
		(codePage: 874, text: "กข", bytes: [0xA1, 0xA2]),
		(codePage: 437, text: "Çüé", bytes: [0x80, 0x81, 0x82]),
	])
	func codePageRoundTrips(codePage: Int, text: String, bytes: [UInt8]) throws {
		let fileBytes = Self.data(bytes)
		let loaded = try load(fileBytes, detectsEncoding: false, forcedCodePage: codePage)

		#expect(loaded.codePage == codePage)
		#expect(loaded.uniMode == UniMode.utf8NoBOM.facadeValue)
		#expect(loaded.documentBytes == Self.data(text))

		let written = try NPCEncoding.fileBytes(
			forDocument: loaded.documentBytes, uniMode: loaded.uniMode, codePage: loaded.codePage)
		#expect(written == fileBytes)
	}

	@Test func unmappableCharacterSavesAsQuestionMark() throws {
		// WideCharToMultiByte's default character is '?' when lpDefaultChar is null; the spec records
		// the lossy save (ENC-SAVE-1). The second scalar is U+10348, a supplementary character.
		let document = Self.data("é\u{10348}")
		let written = try DocumentIO.fileBytes(
			documentBytes: document, uniMode: .utf8NoBOM, codePage: 1252)

		#expect(written == Self.data([0xE9, 0x3F]))
	}

	@Test func bestFitComesFromMicrosoftsTable() throws {
		// Microsoft's WCTABLE for Windows-1252 best-fits U+0100 (Ā) to 'A'.
		let written = try DocumentIO.fileBytes(
			documentBytes: Self.data("Ā"), uniMode: .utf8NoBOM, codePage: 1252)
		#expect(written == Self.data([0x41]))
	}

	// MARK: - ENC-SAVE-1 / ENC-EX-3: atomic save (fix 6)

	@Test func atomicSaveKeepsPermissionsAndExtendedAttributes() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("old\n"), to: "notes.txt", in: directory)
		try FileManager.default.setAttributes([.posixPermissions: 0o640], ofItemAtPath: url.path)
		let attributeName = "com.tessera.test"
		let attributeValue = Self.data("keep me")
		let attached = attributeValue.withUnsafeBytes { buffer in
			setxattr(url.path, attributeName, buffer.baseAddress, buffer.count, 0, 0)
		}
		try #require(attached == 0)
		let created = Date(timeIntervalSince1970: 1_000_000_000)
		let modified = Date(timeIntervalSince1970: 1_100_000_000)
		try FileManager.default.setAttributes(
			[.creationDate: created, .modificationDate: modified], ofItemAtPath: url.path)
		// A group of the user's that is not the folder's, which a new file would take instead.
		var folderInfo = stat()
		try #require(stat(directory.path, &folderInfo) == 0)
		var groups = [gid_t](repeating: 0, count: 64)
		let groupCount = Int(getgroups(Int32(groups.count), &groups))
		let group = try #require(groups.prefix(max(groupCount, 0)).first { $0 != folderInfo.st_gid })
		try #require(chown(url.path, uid_t.max, group) == 0)

		try DocumentIO.save(
			documentBytes: Self.data("new\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)

		#expect(try Data(contentsOf: url) == Self.data("new\n"))
		let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
		#expect((attributes[.posixPermissions] as? NSNumber)?.intValue == 0o640)
		#expect((attributes[.groupOwnerAccountID] as? NSNumber)?.uint32Value == group)
		// The creation date is the original's, as `replaceItemAt` kept it; the modification time is
		// the save's own, never the original's (hardening K7: no `COPYFILE_STAT`).
		#expect(attributes[.creationDate] as? Date == created)
		#expect((attributes[.modificationDate] as? Date).map { $0 > modified } == true)
		let size = attributeValue.count
		var readBack = Data(count: size)
		let read = readBack.withUnsafeMutableBytes { destination in
			getxattr(url.path, attributeName, destination.baseAddress, size, 0, 0)
		}
		#expect(read == size)
		#expect(readBack == attributeValue)
	}

	@Test func savingThroughASymlinkKeepsTheLink() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let target = try write(Self.data("old\n"), to: "target.txt", in: directory)
		let link = directory.appendingPathComponent("link.txt")
		try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
		let linkTargetBefore = try FileManager.default.destinationOfSymbolicLink(atPath: link.path)

		try DocumentIO.save(
			documentBytes: Self.data("new\n"), uniMode: .utf8NoBOM, codePage: -1, to: link)

		#expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == linkTargetBefore)
		#expect(try Data(contentsOf: target) == Self.data("new\n"))
		#expect(try Data(contentsOf: link) == Self.data("new\n"))
	}

	/// The entry a save creates in the folder, seen at the moment the bytes are durable: a directory
	/// of this user's, 0700, holding the staged file, 0600. The bytes go in through the descriptor
	/// that created the file (hardening K7).
	@Test func theStagedBytesLiveInAPrivateDirectory() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("old\n"), to: "doc.txt", in: directory)

		var seen: [String] = []
		try DocumentIO.writeAtomically(Self.data("bytes\n"), to: url) { step in
			guard step == .staged else { return }
			for name in try FileManager.default.contentsOfDirectory(atPath: directory.path)
			where name.hasPrefix(".tessera-") {
				let stage = directory.appendingPathComponent(name)
				let doc = stage.appendingPathComponent("doc")
				let stageAttributes = try FileManager.default.attributesOfItem(atPath: stage.path)
				let docAttributes = try FileManager.default.attributesOfItem(atPath: doc.path)
				seen.append(
					"\(stageAttributes[.type] as? FileAttributeType == .typeDirectory) "
						+ "\(String((stageAttributes[.posixPermissions] as? NSNumber)?.intValue ?? 0, radix: 8)) "
						+ "\((stageAttributes[.ownerAccountID] as? NSNumber)?.uint32Value == getuid()) "
						+ "\(String((docAttributes[.posixPermissions] as? NSNumber)?.intValue ?? 0, radix: 8)) "
						+ String(decoding: try Data(contentsOf: doc), as: UTF8.self))
			}
		}

		#expect(seen == ["true 700 true 600 bytes\n"])
		#expect(try Data(contentsOf: url) == Self.data("bytes\n"))
	}

	/// A volume without ACLs (FAT, ExFAT; measured on an MS-DOS image: `acl_set_fd` fails with
	/// ENOTSUP) inherits nothing, so the save goes on there; any other refusal stops the save before a
	/// byte is written.
	@Test func clearingTheACLIsSkippedOnlyWhereACLsAreNotSupported() throws {
		try DocumentIO.clearInheritedACL(of: -1, path: "/fat/doc.txt") { _, _ in
			errno = ENOTSUP
			return -1
		}
		#expect(throws: DocumentIOError.self) {
			try DocumentIO.clearInheritedACL(of: -1, path: "/apfs/doc.txt") { _, _ in
				errno = EPERM
				return -1
			}
		}
	}

	/// Hardening K2: a directory whose ACL hands a read entry to every new item must not give it to
	/// the staging directory or the staged file, whose bytes are the document's before they become
	/// the file. Both ACLs are read once the bytes are synced, before the swap. The original has no
	/// ACL of its own, so the staged file, which gets the original's ACL before its bytes (K10), must
	/// carry none.
	@Test func theStagedFileCarriesNoInheritedACL() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let original = try write(Self.data("old\n"), to: "doc.txt", in: directory)
		try TestSupport.addACL("everyone allow read,search,file_inherit,directory_inherit", to: directory)
		// The positive control: a file created here the ordinary way does inherit the entry.
		let probe = try write(Self.data("probe\n"), to: "probe.txt", in: directory)
		#expect(try TestSupport.aclEntryCount(atPath: probe.path) == 1)
		#expect(try TestSupport.aclEntryCount(atPath: original.path) == 0)

		var entries: [Int] = []
		try DocumentIO.writeAtomically(Self.data("new\n"), to: original) { step in
			guard step == .staged else { return }
			for name in try FileManager.default.contentsOfDirectory(atPath: directory.path)
			where name.hasPrefix(".tessera-") {
				let stage = directory.appendingPathComponent(name)
				entries.append(try TestSupport.aclEntryCount(atPath: stage.path))
				entries.append(
					try TestSupport.aclEntryCount(atPath: stage.appendingPathComponent("doc").path))
			}
		}

		#expect(entries == [0, 0])
		#expect(try Data(contentsOf: original) == Self.data("new\n"))
		// The file keeps the original's (empty) ACL, as it keeps its mode (ENC-EX-3).
		#expect(try TestSupport.aclEntryCount(atPath: original.path) == 0)
	}

	/// The staged file clears its own ACL too, not only through the staging directory's clear: an entry
	/// it carries when created (put there by the hook, as nothing else can after that clear) is gone
	/// before any byte is written, and the saved file keeps the original's empty ACL (hardening K2).
	@Test func theStagedFileClearsItsOwnACL() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let original = try write(Self.data("old\n"), to: "doc.txt", in: directory)
		var given = false
		var entries: [Int] = []
		try DocumentIO.writeAtomically(Self.data("new\n"), to: original) { step in
			let staged = try FileManager.default.contentsOfDirectory(atPath: directory.path)
				.filter { $0.hasPrefix(".tessera-") }
				.map { directory.appendingPathComponent($0).appendingPathComponent("doc") }
			switch step {
			case .stagedFileCreated:
				for file in staged {
					try TestSupport.addACL("everyone allow read", to: file)
					given = try TestSupport.aclEntryCount(atPath: file.path) == 1
				}
			case .staged:
				entries += try staged.map { try TestSupport.aclEntryCount(atPath: $0.path) }
			default:
				break
			}
		}

		#expect(given)
		#expect(entries == [0])
		#expect(try Data(contentsOf: original) == Self.data("new\n"))
		#expect(try TestSupport.aclEntryCount(atPath: original.path) == 0)
	}

	/// `mkdirat` fails on a name already taken: a staging directory is never reused.
	@Test func theStagingDirectoryRefusesAnExistingName() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let taken = try write(Self.data("first\n"), to: ".tessera-probe", in: directory)
		let folder = open(directory.path, O_RDONLY | O_DIRECTORY)
		try #require(folder >= 0)
		defer { close(folder) }

		#expect(throws: DocumentIOError.self) {
			try DocumentIO.makeStagingDirectory(
				in: folder, named: ".tessera-probe", folderPath: directory.path)
		}
		#expect(try Data(contentsOf: taken) == Self.data("first\n"))
	}

	/// A link planted at the staging name, pointing at a folder the save must not touch: `mkdirat`
	/// never follows, so the creation fails and nothing appears in the linked folder.
	@Test func aSymlinkPlantedAtTheStagingNameIsRefused() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let victim = directory.appendingPathComponent("victim", isDirectory: true)
		try FileManager.default.createDirectory(at: victim, withIntermediateDirectories: false)
		let planted = directory.appendingPathComponent(".tessera-planted")
		try FileManager.default.createSymbolicLink(at: planted, withDestinationURL: victim)
		let folder = open(directory.path, O_RDONLY | O_DIRECTORY)
		try #require(folder >= 0)
		defer { close(folder) }

		#expect(throws: DocumentIOError.self) {
			try DocumentIO.makeStagingDirectory(
				in: folder, named: ".tessera-planted", folderPath: directory.path)
		}
		#expect(try FileManager.default.contentsOfDirectory(atPath: victim.path).isEmpty)
		#expect(
			try FileManager.default.destinationOfSymbolicLink(atPath: planted.path) == victim.path)
	}

	@Test func aSaveLeavesNoTemporaryFileBehind() throws {
		// The staged file is swapped into place (or removed when the swap fails), and the staging
		// directory goes either way: no .tessera-* may survive.
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("original\n"), to: "document.txt", in: directory)

		try DocumentIO.save(
			documentBytes: Self.data("saved\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)
		#expect(try Data(contentsOf: url) == Self.data("saved\n"))
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["document.txt"])

		struct ReplaceRefused: Error {}
		#expect(throws: (any Error).self) {
			try DocumentIO.save(
				documentBytes: Self.data("replacement\n"), uniMode: .utf8NoBOM, codePage: -1, to: url,
				step: { if $0 == .swap { throw ReplaceRefused() } })
		}
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["document.txt"])
		#expect(try Data(contentsOf: url) == Self.data("saved\n"))
	}

	/// The original's hidden and no-dump flags stay on the saved file, as `replaceItemAt` kept them
	/// (hardening K7, step 4).
	@Test func atomicSaveKeepsTheHiddenAndNoDumpFlags() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("old\n"), to: "notes.txt", in: directory)
		let flags = UInt32(UF_HIDDEN) | UInt32(UF_NODUMP)
		try #require(chflags(url.path, flags) == 0)

		try DocumentIO.save(
			documentBytes: Self.data("new\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)

		var info = stat()
		try #require(stat(url.path, &info) == 0)
		#expect(info.st_flags & flags == flags)
		#expect(try Data(contentsOf: url) == Self.data("new\n"))
	}

	/// A file whose permissions refuse this user's write is not saved over, though the folder would
	/// let the swap replace it (hardening K7, step 9): nothing is staged and the bytes stay.
	@Test func savingOverAReadOnlyFileIsRefused() throws {
		// Root passes permission checks whatever the mode bits say, and this fixture needs them to bind.
		try #require(geteuid() != 0, "the fixture needs a 0444 file to refuse this user's write; root would write it")
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("locked\n"), to: "readonly.txt", in: directory)
		try #require(chmod(url.path, 0o444) == 0)

		#expect(throws: DocumentIOError.notWritable(path: url.path)) {
			try DocumentIO.writeAtomically(Self.data("new\n"), to: url)
		}
		#expect(try Data(contentsOf: url) == Self.data("locked\n"))
		#expect(try FileManager.default.contentsOfDirectory(atPath: directory.path) == ["readonly.txt"])
	}

	@Test func saveRefusesWhenTheVolumeHasNoRoom() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("original\n"), to: "big.txt", in: directory)

		#expect(throws: DocumentIOError.notEnoughRoom(path: url.path, needed: 9, available: 8)) {
			try DocumentIO.writeAtomically(Self.data("123456789"), to: url, freeSpace: .reported(8))
		}
		#expect(try Data(contentsOf: url) == Self.data("original\n"))
	}

	@Test func saveSkipsTheFreeSpaceCheckWhenTheVolumeDoesNotReportIt() throws {
		// Buffer.cpp:1547 only refuses when the free-space query succeeded: an unknown answer must not
		// be read as zero free bytes, which would block every save on such a volume.
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("original\n"), to: "unknown.txt", in: directory)

		#expect(throws: DocumentIOError.self) {
			try DocumentIO.writeAtomically(
				Self.data("replacement\n"), to: url, freeSpace: .reported(0))
		}
		try DocumentIO.writeAtomically(Self.data("replacement\n"), to: url, freeSpace: .unknown)

		#expect(try Data(contentsOf: url) == Self.data("replacement\n"))
	}

	@Test func saveFailsWhenTheDirectoryRefusesATemporaryFile() throws {
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o755], ofItemAtPath: directory.path)
			try? FileManager.default.removeItem(at: directory)
		}
		let url = try write(Self.data("original\n"), to: "locked.txt", in: directory)
		try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: directory.path)

		#expect(throws: DocumentIOError.self) {
			try DocumentIO.save(
				documentBytes: Self.data("replacement\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)
		}
		#expect(try Data(contentsOf: url) == Self.data("original\n"))
	}

	@Test func creatingANewFileInAReadOnlyFolderFailsWithATypedError() throws {
		// The new-file path creates the target itself; a folder that refuses it is the same typed
		// error as a folder that refuses the temporary file.
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o755], ofItemAtPath: directory.path)
			try? FileManager.default.removeItem(at: directory)
		}
		try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: directory.path)
		let url = directory.appendingPathComponent("new-file.txt")

		#expect(throws: DocumentIOError.directoryNotWritable(path: directory.path)) {
			try DocumentIO.writeAtomically(Self.data("hello\n"), to: url)
		}
		#expect(!FileManager.default.fileExists(atPath: url.path))
	}

	@Test func saveFailureDuringTheReplaceKeepsTheOriginalAndTheBufferDirty() throws {
		let store = try makeStore()
		// The bytes are staged, then the swap fails: the original must be untouched, the buffer dirty,
		// and the staging directory removed.
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("original\n"), to: "target.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.editor.setText(Self.data("edited\n"))
		#expect(buffer.isDirty)

		struct ReplaceRefused: Error {}
		store.ioStep = { if $0 == .swap { throw ReplaceRefused() } }
		#expect(throws: (any Error).self) {
			try buffer.save()
		}

		#expect(buffer.isDirty)
		#expect(buffer.fileURL == url)
		#expect(try Data(contentsOf: url) == Self.data("original\n"))
		let leftovers = try FileManager.default.contentsOfDirectory(atPath: directory.path)
		#expect(leftovers == ["target.txt"])
	}

	@Test func savingOverADirectoryIsRefused() throws {
		// The swap would trade an empty directory for the file: refuse before writing.
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let target = directory.appendingPathComponent("a-directory")
		try FileManager.default.createDirectory(at: target, withIntermediateDirectories: true)

		#expect(throws: DocumentIOError.notWritable(path: target.path)) {
			try DocumentIO.writeAtomically(Self.data("x"), to: target)
		}
		var isDirectory: ObjCBool = false
		#expect(FileManager.default.fileExists(atPath: target.path, isDirectory: &isDirectory))
		#expect(isDirectory.boolValue)
	}

	@Test func newFileGetsTheModeAPlainOpenWouldGive() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("created.txt")

		try DocumentIO.save(
			documentBytes: Self.data("hello\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)

		let mask = Darwin.umask(0)
		_ = Darwin.umask(mask)
		let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
		#expect((attributes[.posixPermissions] as? NSNumber)?.intValue == 0o666 & ~Int(mask))
	}

	@Test func failedSaveThroughABufferKeepsItDirty() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o755], ofItemAtPath: directory.path)
			try? FileManager.default.removeItem(at: directory)
		}
		let url = try write(Self.data("original\n"), to: "document.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.editor.setText(Self.data("edited\n"))
		#expect(buffer.isDirty)

		try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: directory.path)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
		#expect(throws: (any Error).self) {
			try buffer.save()
		}

		#expect(buffer.isDirty)
		#expect(try Data(contentsOf: url) == Self.data("original\n"))
	}

	// MARK: - ENC-MENU-1: Encode in (fix 2)

	@Test func encodeInChangesTheModeWithoutReloading() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("first\n"), to: "mode.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.editor.setText(Self.data("edited\n"))
		#expect(buffer.isDirty)

		try await buffer.encode(in: .utf16LE, options: loadOptions(), prompts: prompting())

		// No code page on the buffer: only the mode changes, the text is untouched and dirty is
		// neither cleared nor re-set (NppCommands.cpp:3091-3098).
		#expect(buffer.encoding.uniMode == .utf16LE)
		#expect(buffer.text == Self.data("edited\n"))
		#expect(buffer.isDirty)
	}

	@Test func encodeInAbortsWhenTheSavePromptIsDeclined() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data([0x63, 0x61, 0x66, 0xE9, 0x0A]), to: "cp.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		#expect(buffer.encoding.codePage == 1252)
		try buffer.editor.setText(Self.data("edited\n"))

		try await buffer.encode(
			in: .utf8, options: loadOptions(), prompts: prompting(saveCurrentModification: false))

		// Nothing happens: still the same code page, mode and text.
		#expect(buffer.encoding.codePage == 1252)
		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.text == Self.data("edited\n"))
		#expect(buffer.isDirty)
		#expect(try Data(contentsOf: url) == Self.data([0x63, 0x61, 0x66, 0xE9, 0x0A]))
	}

	@Test func encodeInWithACodePageSavesThenReloadsFromDisk() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data([0x63, 0x61, 0x66, 0xE9, 0x0A]), to: "cp.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.editor.setText(Self.data("café (edited)\n"))
		var saved = false

		// Yes to "Save Current Modification" saves and empties the undo history; yes to "Lose Undo
		// Ability" lets the code page be cleared and the file reloaded (NppCommands.cpp:3036-3089).
		try await buffer.encode(
			in: .utf8NoBOM, options: loadOptions(),
			prompts: prompting(
				saveCurrentModification: true, loseUndoAbility: true,
				save: { _ in
					try buffer.save()
					saved = true
					return true
				}))

		#expect(saved)
		#expect(buffer.text == Self.data("café (edited)\n"))
		#expect(!buffer.isDirty)
		// The reload detects the file again: 1252 bytes, no BOM, no UTF-8 → the default code page.
		#expect(buffer.encoding.codePage == 1252)
	}

	@Test func encodeInWithACodePageAbortsWhenTheUndoWarningIsDeclined() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data([0x63, 0x61, 0x66, 0xE9, 0x0A]), to: "cp.txt", in: directory)

		// Clean after an edit and its undo: the first prompt is skipped and the undo warning is
		// what decides, which is the state NppCommands.cpp:3055 asks about.
		// Edited, then saved by the user: clean, with the undo history still available. That is the
		// state the undo warning asks about (the encoding prompts' own save empties undo instead).
		let buffer = try store.openBuffer(url: url, options: loadOptions())
		Self.data("x").withUnsafeBytes { bytes in
			_ = buffer.editor.send(
				Sci.SCI_INSERTTEXT, wParam: 0, lParam: Int(bitPattern: bytes.baseAddress))
		}
		try buffer.save()
		#expect(!buffer.isDirty)
		#expect(buffer.canUndo)

		var askedUndo = false
		try await buffer.encode(
			in: .utf16LE, options: loadOptions(),
			prompts: BufferPrompts(
				saveCurrentModification: { false },
				loseUndoAbility: {
					askedUndo = true
					return false
				},
				reloadLosingChanges: { false },
				save: { _ in false }))

		#expect(askedUndo)
		// Aborted: still no code page cleared, no reload, undo history intact.
		#expect(buffer.encoding.codePage == 1252)
		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.canUndo)
	}

	// MARK: - ENC-MENU-1: Character sets (fix 2)

	@Test func characterSetsAppliesTheChosenCodePageAndReloads() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("abc\n"), to: "charset.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try await buffer.encode(inCodePage: 1251, options: loadOptions(), prompts: prompting())

		// A clean buffer gets the code page and uniUTF8_NoBOM, then the file is reloaded through that
		// code page (NppCommands.cpp:3155-3170).
		#expect(buffer.encoding.codePage == 1251)
		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.text == Self.data("abc\n"))
		#expect(!buffer.isDirty)
	}

	@Test func characterSetsOnAnUntitledBufferKeepsTheCodePage() async throws {
		let store = try makeStore()
		let buffer = try store.newUntitledBuffer()
		try buffer.editor.setText(Self.data("text\n"))

		try await buffer.encode(
			inCodePage: 1251, options: loadOptions(),
			prompts: prompting(
				saveCurrentModification: true, loseUndoAbility: true,
				save: { _ in
					// No file to save to: the buffer stays dirty, which aborts the change below.
					false
				}))

		#expect(buffer.encoding.codePage == -1)

		let cleanBuffer = try store.newUntitledBuffer()
		try await cleanBuffer.encode(inCodePage: 1251, options: loadOptions(), prompts: prompting())
		#expect(cleanBuffer.encoding.codePage == 1251)
		#expect(cleanBuffer.fileURL == nil)
	}

	@Test func characterSetsLeavesTheBufferAloneWhenStillDirty() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("abc\n"), to: "dirty.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.editor.setText(Self.data("edited\n"))

		// The first prompt says yes, but the save is cancelled: still dirty, so nothing changes.
		try await buffer.encode(
			inCodePage: 1251, options: loadOptions(),
			prompts: prompting(
				saveCurrentModification: true, loseUndoAbility: true, save: { _ in false }))

		#expect(buffer.encoding.codePage == -1)
		#expect(buffer.text == Self.data("edited\n"))
		#expect(buffer.isDirty)
	}

	// MARK: - ENC-MENU-1: Convert to (fix 2)

	@Test func convertingMarksTheSavePointDirtySoUndoKeepsItDirty() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("first\n"), to: "convert.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.convert(to: .utf8, ansiCodePage: 1252)
		#expect(buffer.isDirty)

		// Type, then undo back to the conversion: the buffer must stay dirty, because the undo
		// history was emptied and the save point itself was marked (NppCommands.cpp:3421-3424).
		try buffer.editor.setText(Self.data("first edited\n"))
		#expect(buffer.isDirty)
		buffer.editor.send(Sci.SCI_UNDO)
		#expect(buffer.isDirty)

		buffer.editor.send(Sci.SCI_EMPTYUNDOBUFFER)
		buffer.editor.send(Sci.SCI_SETSAVEPOINT)
		#expect(buffer.isDirty)
	}

	@Test func convertToANSIDoesNothing() throws {
		let store = try makeStore()
		let buffer = try store.newUntitledBuffer()
		try buffer.editor.setText(Self.data("text\n"))
		let modeBefore = buffer.encoding.uniMode

		try buffer.convert(to: .ansi, ansiCodePage: 1252)

		#expect(buffer.encoding.uniMode == modeBefore)
	}

	// MARK: - ENC-RELOAD-1: Reload from Disk (fix 3)

	@Test func reloadFromDiskAsksAndAbortsOnNo() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("on disk\n"), to: "reload.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.editor.setText(Self.data("edited\n"))

		try await buffer.reloadFromDisk(
			options: loadOptions(), prompts: prompting(reloadLosingChanges: false))

		#expect(buffer.text == Self.data("edited\n"))
		#expect(buffer.isDirty)
	}

	@Test func reloadFromDiskStartsFromTheBuffersOwnCodePage() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		// Thai in Windows-874: a code page uchardet cannot confirm, so a reload that forgot the
		// buffer's code page would fall back to the default (1252) instead.
		let url = try write(Self.data([0xA1, 0xA2]), to: "thai.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try await buffer.encode(inCodePage: 874, options: loadOptions(), prompts: prompting())
		#expect(buffer.encoding.codePage == 874)

		try buffer.editor.setText(Self.data("changed\n"))
		try await buffer.reloadFromDisk(
			options: loadOptions(), prompts: prompting(reloadLosingChanges: true))

		// Buffer.cpp:1095: the reload starts from the buffer's code page, so detection cannot
		// re-decide it.
		#expect(buffer.encoding.codePage == 874)
		#expect(buffer.text == Self.data("กข"))
		#expect(!buffer.isDirty)
	}


	// MARK: - The free-space check (ENC-SAVE-1, Buffer.cpp:1540-1560)

	@Test func theFreeSpaceAnswerPrefersAPositiveImportantUsageValue() {
		// `volumeAvailableCapacityForImportantUsage` is 0 — not nil — on volumes that do not report it
		// (NFS and autofs mounts), so a 0 there must not be read as "no room".
		#expect(DocumentIO.freeSpace(importantUsage: 0, plain: 500) == .reported(500))
		#expect(DocumentIO.freeSpace(importantUsage: 100, plain: 500) == .reported(100))
		#expect(DocumentIO.freeSpace(importantUsage: nil, plain: 500) == .reported(500))
		// Neither value known: no check at all, as when the free-space query fails in Notepad++.
		#expect(DocumentIO.freeSpace(importantUsage: nil, plain: nil) == .unknown)
		#expect(DocumentIO.freeSpace(importantUsage: 0, plain: nil) == .unknown)
	}

	@Test func aSaveOnAVolumeThatReportsNoCapacityStillWrites() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("original\n"), to: "nfs.txt", in: directory)

		// The volume answered with the values such a mount reports: the check is skipped.
		let freeSpace = DocumentIO.freeSpace(importantUsage: 0, plain: nil)
		#expect(freeSpace == .unknown)
		try DocumentIO.writeAtomically(Self.data("replacement\n"), to: url, freeSpace: freeSpace)

		#expect(try Data(contentsOf: url) == Self.data("replacement\n"))
	}

	// MARK: - Save As onto a writable file lifts a read-only state (Buffer.cpp:1712, 1730-1731)

	@Test func saveAsLiftsTheReadOnlyStateOntoTheNewFile() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o644],
				ofItemAtPath: directory.appendingPathComponent("locked.txt").path)
			try? FileManager.default.removeItem(at: directory)
		}
		let locked = try write(Self.data("locked\n"), to: "locked.txt", in: directory)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: locked.path)
		let copy = directory.appendingPathComponent("copy.txt")

		let buffer = try store.openBuffer(url: locked, options: loadOptions())
		#expect(buffer.isReadOnly)
		#expect(buffer.needsSaveAs)

		try buffer.save(to: copy, binding: try .destination(copy))

		// The new file's attributes decide (Buffer.cpp:1730-1731, ScintillaEditView.cpp:2478): the
		// copy is editable and Save writes in place instead of routing to Save As.
		#expect(!buffer.isReadOnly)
		#expect(!buffer.isFileReadOnly)
		#expect(!buffer.needsSaveAs)
		#expect(try Data(contentsOf: copy) == Self.data("locked\n"))
		try store.editor(for: buffer).setText(Self.data("editable\n"))
		try buffer.save()
		#expect(try Data(contentsOf: copy) == Self.data("editable\n"))
	}

	// MARK: - The encoding prompts save the buffer being re-encoded

	@Test func theEncodingPromptsSaveTheBufferBeingReEncodedNotTheActiveOne() async throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let first = try write(Self.data("first\n"), to: "prompt-a.txt", in: directory)
		let second = try write(Self.data("second\n"), to: "prompt-b.txt", in: directory)

		let a = try store.openBuffer(url: first, options: loadOptions())
		let b = try store.openBuffer(url: second, options: loadOptions())
		try store.editor(for: b).setText(Self.data("second edited\n"))

		var saved: [Buffer] = []
		let prompts = BufferPrompts(
			saveCurrentModification: { true },
			loseUndoAbility: { true },
			reloadLosingChanges: { true },
			save: { buffer in
				saved.append(buffer)
				try buffer.save()
				return true
			})

		try await b.encode(inCodePage: 1252, options: loadOptions(), prompts: prompts)

		// The prompt's save acts on the buffer being re-encoded, never on another tab
		// (NppCommands.cpp:3036-3089).
		#expect(saved.map(\.id) == [b.id])
		#expect(try Data(contentsOf: second) == Self.data("second edited\n"))
		#expect(try Data(contentsOf: first) == Self.data("first\n"))
		#expect(a.id != b.id)
	}

	// MARK: - Buffer model

	@Test func openingAFileSetsEncodingEOLAndReadOnly() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(
			Self.data([0xFF, 0xFE]) + Self.data("one\r\ntwo\r\n").withUTF16LE(), to: "utf16.txt",
			in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())

		#expect(buffer.name == "utf16.txt")
		#expect(buffer.encoding.uniMode == .utf16LE)
		#expect(buffer.encoding.codePage == -1)
		#expect(buffer.eol == .windows)
		#expect(!buffer.isReadOnly)
		#expect(!buffer.isDirty)
	}

	@Test func readOnlyFileOpensReadOnlyAndIsNotDirty() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o644],
				ofItemAtPath: directory.appendingPathComponent("readonly.txt").path)
			try? FileManager.default.removeItem(at: directory)
		}
		let url = try write(Self.data("locked\n"), to: "readonly.txt", in: directory)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)

		let buffer = try store.openBuffer(url: url, options: loadOptions())

		#expect(buffer.isReadOnly)
		#expect(buffer.editor.isReadOnly)
		#expect(!buffer.isDirty)
		#expect(throws: EditorError.self) {
			try buffer.editor.setText(Self.data("nope"))
		}
		#expect(buffer.text == Self.data("locked\n"))
	}

	@Test func bufferSaveWritesNotepadPlusBytesAndClearsDirty() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("first\n"), to: "save-me.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		try buffer.convert(to: .utf8, ansiCodePage: 1252)
		#expect(buffer.isDirty)
		#expect(buffer.encoding.hasBOM)
		try buffer.save()

		#expect(try Data(contentsOf: url) == Self.data([0xEF, 0xBB, 0xBF]) + Self.data("first\n"))
		#expect(!buffer.isDirty)
		#expect(buffer.name == "save-me.txt")
	}

	@Test func reopeningASavedUTF16LEFileShowsItsEncodingAndEOL() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("saved.txt")

		let text = Self.data("first line\r\nsecond line\r\n")
		try DocumentIO.save(documentBytes: text, uniMode: .utf16LE, codePage: -1, to: url)
		#expect(try Data(contentsOf: url) == Self.data([0xFF, 0xFE]) + text.withUTF16LE())

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		#expect(buffer.encoding.displayName == "UTF-16 LE BOM")
		#expect(buffer.eol.displayName == "Windows (CR LF)")
		#expect(buffer.encoding.codePage == -1)
		#expect(buffer.text == text)
		#expect(!buffer.isDirty)
	}

	@Test func eolConversionRewritesEveryLineBreak() throws {
		let store = try makeStore()
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = try write(Self.data("a\r\nb\r\n"), to: "eol.txt", in: directory)

		let buffer = try store.openBuffer(url: url, options: loadOptions())
		buffer.convertEOL(to: .unix)

		#expect(buffer.text == Self.data("a\nb\n"))
		#expect(buffer.eol == .unix)
		#expect(buffer.isDirty)
		#expect(editorEOLMode(of: buffer) == EOLType.unix.scintillaEOLMode)
	}

	// MARK: - Untitled numbering

	@Test func untitledDocumentsTakeTheLowestFreeNumber() throws {
		// nextUntitledNewNumber, Buffer.cpp:1747-1795.
		let store = try makeStore()
		let first = try store.newUntitledBuffer()
		let second = try store.newUntitledBuffer()
		#expect(first.name == "new 1")
		#expect(second.name == "new 2")
		#expect(first.isUntitled)

		store.addReference(first, in: .main)
		store.removeReference(first, from: .main)
		let third = try store.newUntitledBuffer()
		#expect(third.name == "new 1")

		let fourth = try store.newUntitledBuffer()
		#expect(fourth.name == "new 3")
	}

	@Test func newDocumentDefaultsMatchNotepadPlus() throws {
		let store = try makeStore()
		let buffer = try store.newUntitledBuffer()

		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.encoding.codePage == -1)
		// `osdefault` is LF on macOS (ENC-EOL-1, X5).
		#expect(buffer.eol == .unix)
		#expect(buffer.text.isEmpty)
		#expect(!buffer.isDirty)
	}

	// MARK: - Encoding menu catalogue

	@Test func characterSetsMatchTheEncodingMapperTable() {
		let entries = EncodingCatalog.allEntries
		#expect(entries.count == 46)
		for entry in entries {
			#expect(
				EncodingCatalog.menuIndex(forCodePage: entry.codePage) >= 0,
				"\(entry.label) (\(entry.codePage)) is not in EncodingMapper.cpp")
		}
		#expect(EncodingCatalog.encoding(forMenuIndex: 2) == 1252)
		#expect(EncodingCatalog.encoding(forMenuIndex: 42) == 932)
	}

	@Test func statusBarEncodingNamesMatchNotepadPlus() {
		#expect(EncodingCatalog.displayName(uniMode: .ansi, codePage: -1) == "ANSI")
		#expect(EncodingCatalog.displayName(uniMode: .utf8, codePage: -1) == "UTF-8-BOM")
		#expect(EncodingCatalog.displayName(uniMode: .utf8NoBOM, codePage: -1) == "UTF-8")
		#expect(EncodingCatalog.displayName(uniMode: .utf16BE, codePage: -1) == "UTF-16 BE BOM")
		#expect(EncodingCatalog.displayName(uniMode: .utf16LE, codePage: -1) == "UTF-16 LE BOM")
		#expect(EncodingCatalog.displayName(uniMode: .utf16BENoBOM, codePage: -1) == "UTF-16 Big Endian")
		#expect(
			EncodingCatalog.displayName(uniMode: .utf16LENoBOM, codePage: -1) == "UTF-16 Little Endian")
		#expect(EncodingCatalog.displayName(uniMode: .utf8NoBOM, codePage: 932) == "Shift-JIS")
	}
}

// MARK: - Helpers

extension Data {
	/// Re-encodes these bytes as UTF-16 little endian without a BOM.
	fileprivate func withUTF16LE() -> Data {
		let text = String(decoding: self, as: UTF8.self)
		var data = Data()
		for unit in text.utf16 {
			data.append(UInt8(unit & 0xFF))
			data.append(UInt8(unit >> 8))
		}
		return data
	}

	/// Re-encodes these bytes as UTF-16 big endian without a BOM.
	fileprivate func withUTF16BE() -> Data {
		let text = String(decoding: self, as: UTF8.self)
		var data = Data()
		for unit in text.utf16 {
			data.append(UInt8(unit >> 8))
			data.append(UInt8(unit & 0xFF))
		}
		return data
	}
}
