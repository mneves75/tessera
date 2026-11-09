import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// Load, EOL, save and untitled-naming behavior. Each test fails if its Notepad++ rule breaks; the
/// rule's source is cited next to the assertion that proves it.
@MainActor
struct EncodingTests {
	init() {
		// The engine's Cocoa view asks AppKit for cursors while it initialises.
		_ = NSApplication.shared
	}

	// MARK: - Fixtures

	private static func data(_ bytes: [UInt8]) -> Data {
		Data(bytes)
	}

	private static func data(_ string: String) -> Data {
		Data(string.utf8)
	}

	private func load(
		_ bytes: Data, detectsEncoding: Bool = true, ansiCodePage: Int = 1252, forcedCodePage: Int = -1
	) throws -> NPCLoadResult {
		let options = NPCLoadOptions()
		options.detectsEncoding = detectsEncoding
		options.ansiCodePage = ansiCodePage
		options.forcedCodePage = forcedCodePage
		return try NPCEncoding.loadBytes(bytes, options: options)
	}

	/// A private directory per test, removed afterwards.
	private func makeTemporaryDirectory() throws -> URL {
		let url = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraTests-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
		return url
	}

	// MARK: - Load: BOM and detection

	@Test func utf8BOMDecodesToUTF8WithBOM() throws {
		let bytes = Self.data([0xEF, 0xBB, 0xBF]) + Self.data("héllo")
		let result = try load(bytes)

		// Utf8_16.cpp:279-291: EF BB BF selects uniUTF8; the BOM clears any code page
		// (Buffer.cpp:2255-2263).
		#expect(result.detectedUniMode == UniMode.utf8.facadeValue)
		#expect(result.uniMode == .utf8)
		#expect(result.codePage == -1)
		#expect(result.hasBOM)
		#expect(result.documentBytes == Self.data("héllo"))
		#expect(result.scintillaCodePage == 65001)
	}

	@Test func utf16BEBOMDecodesToUTF8() throws {
		// "ab" in UTF-16 BE with BOM.
		let bytes = Self.data([0xFE, 0xFF, 0x00, 0x61, 0x00, 0x62])
		let result = try load(bytes)

		#expect(result.detectedUniMode == .utf16BE)
		#expect(result.hasBOM)
		#expect(result.documentBytes == Self.data("ab"))
		#expect(result.scintillaCodePage == 65001)
	}

	@Test func utf16LEBOMDecodesToUTF8() throws {
		let bytes = Self.data([0xFF, 0xFE, 0x61, 0x00, 0x62, 0x00])
		let result = try load(bytes)

		#expect(result.detectedUniMode == .utf16LE)
		#expect(result.hasBOM)
		#expect(result.documentBytes == Self.data("ab"))
	}

	@Test func utf16LEWithoutBOMIsDetected() throws {
		// Utf8_16.cpp:250-253: even length, byte 0 non-zero, byte 1 zero, and IsTextUnicode's
		// statistics test agreeing — "hello" in UTF-16 LE.
		let bytes = Self.data([0x68, 0x00, 0x65, 0x00, 0x6C, 0x00, 0x6C, 0x00, 0x6F, 0x00])
		let result = try load(bytes)

		#expect(result.detectedUniMode == .utf16LENoBOM)
		#expect(!result.hasBOM)
		#expect(result.documentBytes == Self.data("hello"))
	}

	@Test func utf16BEWithoutBOMIsNotDetectedAndStaysANSI() throws {
		// Utf8_16.cpp:255-261: big-endian detection without a BOM was removed, so these bytes fall
		// through to utf8_7bits_8bits, which sees NUL and answers "8 bits".
		let bytes = Self.data([0x00, 0x68, 0x00, 0x65, 0x00, 0x6C])
		let result = try load(bytes)

		#expect(result.detectedUniMode == .ansi)
		#expect(result.documentBytes == bytes)
		#expect(result.scintillaCodePage == 1252)
	}

	@Test func asciiIsDetectedAs7Bit() throws {
		let result = try load(Self.data("plain ASCII text\n"))

		// Utf8_16.cpp:45-135 answers ascii7bits; resolveLoadedEncoding (Buffer.cpp:1161-1175) then
		// stores UTF-8 because "Apply to opened ANSI files" is on.
		#expect(result.detectedUniMode == .ascii7Bit)
		#expect(result.uniMode == .utf8NoBOM)
		#expect(result.codePage == -1)
		#expect(result.scintillaCodePage == 65001)
	}

	@Test func validUTF8IsDetectedAsUTF8() throws {
		let bytes = Self.data("héllo — 日本語\n")
		let result = try load(bytes)

		#expect(result.detectedUniMode == .utf8NoBOM)
		#expect(result.uniMode == .utf8NoBOM)
		#expect(result.codePage == -1)
		#expect(result.documentBytes == bytes)
	}

	@Test func nulByteMakesUTF8NotUTF8() throws {
		// Utf8_16.cpp:55-60: a NUL means "not UTF-8", so the file stays raw ANSI bytes.
		let bytes = Self.data([0x61, 0x00, 0x62])
		let result = try load(bytes)

		#expect(result.detectedUniMode == .ansi)
		#expect(result.codePage == -1)
		#expect(result.documentBytes == bytes)
	}

	@Test func latin1WithDetectionOffIsRawANSI() throws {
		// "café" in Windows-1252. No BOM, detection off: Utf8_16's own test rejects E9 as UTF-8.
		let bytes = Self.data([0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A])
		let result = try load(bytes, detectsEncoding: false, ansiCodePage: 1252)

		#expect(result.detectedUniMode == .ansi)
		#expect(result.uniMode == .ansi)
		#expect(result.codePage == -1)
		#expect(result.documentBytes == bytes)
		// The Scintilla code page of a raw ANSI document is the ANSI code page (Buffer.cpp:2095 sets
		// UTF-8 only when a code page was detected or forced).
		#expect(result.scintillaCodePage == 1252)
		#expect(result.eol == .windows)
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

		// FileManager::detectCodepage (Buffer.cpp:1934) through EncodingMapper, then
		// WcharMbcsConvertor::encode to UTF-8 (Buffer.cpp:2295-2304).
		#expect(result.codePage == 932)
		#expect(result.uniMode == .utf8NoBOM)
		#expect(result.documentBytes == Self.data("これは日本語のテキストです。文字コードの判定をテストしています。"))
		#expect(result.scintillaCodePage == 65001)
	}

	@Test func tis620DetectionIsIgnored() throws {
		// detectCodepage ignores a TIS-620 answer because uchardet confuses UTF-8 with it
		// (Buffer.cpp:1942-1944).
		let bytes = Self.data("Привет, мир! Это проверка кодировки UTF-8.")
		_ = try load(bytes, detectsEncoding: true)
	}

	@Test func fourByteUTF8CharacterSplitAcrossTheBlockBoundaryStaysIntact() throws {
		// blockSize is 128 * 1024 + 4 (Buffer.cpp:56). Put a 4-byte character so that its first byte
		// is the last byte of the first block: [131075 'a'] + 😀 + tail.
		let emoji = "😀"
		var bytes = Data(repeating: 0x61, count: 131_075)
		bytes.append(Self.data(emoji))
		bytes.append(Self.data("tail"))
		let result = try load(bytes)

		// UTF-8 passes through unvalidated (Buffer.cpp:2287-2290), so no block boundary can cut a
		// character in the document, and the text decodes to the character the file holds.
		#expect(result.documentBytes == bytes)
		#expect(String(decoding: result.documentBytes, as: UTF8.self).hasSuffix("\(emoji)tail"))
	}

	@Test func utf16SurrogatePairSplitAcrossTheBlockBoundaryDecodesIntact() throws {
		// A UTF-16 surrogate pair whose two units straddle the block boundary: the high surrogate is
		// the last unit of the first block, the low surrogate the first unit of the second. The carry
		// is Utf16_Iter's eSurrogate state (Utf8_16.cpp:130, 208-216), not a byte carry.
		let head = String(repeating: "a", count: 32_768)  // 65 536 bytes of UTF-16
		let text = head + "😀\n"
		var bytes = Self.data([0xFF, 0xFE])
		bytes.append(Self.data(text).withUTF16LE())
		let result = try load(bytes)

		#expect(result.detectedUniMode == .utf16LE)
		#expect(result.documentBytes == Self.data(text))
	}

	@Test func emptyFileIsUTF8WithNoBytes() throws {
		let result = try load(Data())

		// loadFileData, Buffer.cpp:246-252: an empty file with the UTF-8 new-document default and
		// "Apply to opened ANSI files" on is loaded as UTF-8.
		#expect(result.uniMode == .utf8NoBOM)
		#expect(result.codePage == -1)
		#expect(result.documentBytes.isEmpty)
		// No line break, so getEOLFormatForm answers unknown (Buffer.cpp:69-93); the buffer fills in
		// the new-document default.
		#expect(result.eol == .unknown)
	}

	// MARK: - EOL

	@Test func firstLineBreakDecidesTheEOLType() throws {
		// getEOLFormatForm, Buffer.cpp:69-93.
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
		// UTF-16 LE without BOM cannot have its line breaks read from raw bytes, so the EOL must come
		// from the converted UTF-8 (Buffer.cpp:2310-2313).
		let text = "a\r\nb\n"
		let bytes = Self.data(text).withUTF16LE()
		let result = try load(bytes)

		#expect(result.detectedUniMode == .utf16LENoBOM)
		#expect(result.eol == .windows)
	}

	// MARK: - Save: byte-exact round trips

	/// One row of the round-trip table: the bytes on disk, the document Scintilla receives, what
	/// Utf8_16 detects, and the buffer mode the bytes belong to.
	private struct RoundTripCase: Sendable {
		let name: String
		let file: Data
		let document: Data
		let detected: UniMode
		let mode: UniMode
	}

	nonisolated private static func roundTripCases() -> [RoundTripCase] {
		let ascii = Data("line one\r\nline two\r\n".utf8)
		let accented = Data("héllo\r\nwörld\r\n".utf8)
		return [
			RoundTripCase(
				name: "ascii7Bit", file: ascii, document: ascii, detected: .ascii7Bit,
				mode: .ascii7Bit),
			RoundTripCase(
				name: "ansi", file: Data([0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A]),
				document: Data([0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A]), detected: .ansi, mode: .ansi),
			RoundTripCase(
				name: "utf8", file: Data([0xEF, 0xBB, 0xBF]) + accented, document: accented,
				detected: .utf8, mode: .utf8),
			RoundTripCase(
				name: "utf8NoBOM", file: accented, document: accented, detected: .utf8NoBOM,
				mode: .utf8NoBOM),
			RoundTripCase(
				name: "utf16BE", file: Data([0xFE, 0xFF]) + accented.withUTF16BE(),
				document: accented, detected: .utf16BE, mode: .utf16BE),
			RoundTripCase(
				name: "utf16LE", file: Data([0xFF, 0xFE]) + accented.withUTF16LE(),
				document: accented, detected: .utf16LE, mode: .utf16LE),
			// UTF-16 without a BOM: little endian is detected; big endian is not detected at all
			// (Utf8_16.cpp:255-261), so its bytes are only reproducible from the document text and
			// that mode.
			RoundTripCase(
				name: "utf16BENoBOM", file: ascii.withUTF16BE(), document: ascii, detected: .ansi,
				mode: .utf16BENoBOM),
			RoundTripCase(
				name: "utf16LENoBOM", file: ascii.withUTF16LE(), document: ascii,
				detected: .utf16LENoBOM, mode: .utf16LENoBOM),
		]
	}

	@Test(arguments: roundTripCases())
	private func saveRoundTripsEveryUniModeExactly(testCase: RoundTripCase) throws {
		if testCase.mode != .utf16BENoBOM {
			// Big-endian UTF-16 without a BOM is not detected, so its document is the raw ANSI
			// interpretation, not text; every other mode is loaded back to the same document.
			let loaded = try load(testCase.file, detectsEncoding: false)
			#expect(loaded.detectedUniMode == testCase.detected.facadeValue)
			#expect(loaded.documentBytes == testCase.document)
		}

		let written = try NPCEncoding.fileBytes(
			forDocument: testCase.document, uniMode: testCase.mode.facadeValue, codePage: -1)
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

		// Bytes of a code page are converted to UTF-8 for the document (Buffer.cpp:2295-2304) and the
		// buffer keeps the code page, not an ANSI mode (Buffer.cpp:1166-1171).
		#expect(loaded.codePage == codePage)
		#expect(loaded.uniMode == .utf8NoBOM)
		#expect(loaded.documentBytes == Self.data(text))

		// ... and converted back on save (Buffer.cpp:1616-1630).
		let written = try NPCEncoding.fileBytes(
			forDocument: loaded.documentBytes, uniMode: loaded.uniMode,
			codePage: loaded.codePage)
		#expect(written == fileBytes)
	}

	@Test func unmappableCharacterSavesAsQuestionMark() throws {
		// WideCharToMultiByte's default character is '?' when lpDefaultChar is null; the spec records
		// the lossy save (05-encodings.md, ENC-SAVE-1).
		let document = Self.data("é𐍈")  // 0xE9, then U+10FF48 (not in Windows-1252)
		let written = try NPCEncoding.fileBytes(
			forDocument: document, uniMode: UniMode.utf8NoBOM.facadeValue, codePage: 1252)

		#expect(written == Self.data([0xE9, 0x3F]))
	}

	// MARK: - Save: file replacement

	@Test func atomicSaveKeepsPermissionsAndExtendedAttributes() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("notes.txt")
		try Self.data("old\n").write(to: url)
		try FileManager.default.setAttributes([.posixPermissions: 0o640], ofItemAtPath: url.path)
		let attributeName = "com.tessera.test"
		let attributeValue = Self.data("keep me")
		let attached = attributeValue.withUnsafeBytes { buffer in
			setxattr(url.path, attributeName, buffer.baseAddress, buffer.count, 0, 0)
		}
		try #require(attached == 0)

		try DocumentIO.save(
			documentBytes: Self.data("new\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)

		#expect(try Data(contentsOf: url) == Self.data("new\n"))
		let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
		#expect((attributes[.posixPermissions] as? NSNumber)?.intValue == 0o640)
		let attributeSize = getxattr(url.path, attributeName, nil, 0, 0, 0)
		#expect(attributeSize == attributeValue.count)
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
		let target = directory.appendingPathComponent("target.txt")
		let link = directory.appendingPathComponent("link.txt")
		try Self.data("old\n").write(to: target)
		try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
		let linkTargetBefore = try FileManager.default.destinationOfSymbolicLink(atPath: link.path)

		try DocumentIO.save(
			documentBytes: Self.data("new\n"), uniMode: .utf8NoBOM, codePage: -1, to: link)

		// The link is untouched and its target holds the new bytes.
		#expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == linkTargetBefore)
		#expect(try Data(contentsOf: target) == Self.data("new\n"))
		#expect(try Data(contentsOf: link) == Self.data("new\n"))
	}

	@Test func saveIntoAReadOnlyFileAndDirectoryFailsAndKeepsTheBytes() throws {
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o755], ofItemAtPath: directory.path)
			try? FileManager.default.removeItem(at: directory)
		}
		let url = directory.appendingPathComponent("locked.txt")
		try Self.data("original\n").write(to: url)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
		try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: directory.path)

		#expect(throws: DocumentIOError.self) {
			try DocumentIO.save(
				documentBytes: Self.data("replacement\n"), uniMode: .utf8NoBOM, codePage: -1, to: url)
		}
		#expect(try Data(contentsOf: url) == Self.data("original\n"))
	}

	@Test func failedSaveThroughABufferKeepsItDirty() throws {
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o755], ofItemAtPath: directory.path)
			try? FileManager.default.removeItem(at: directory)
		}
		let url = directory.appendingPathComponent("document.txt")
		try Self.data("original\n").write(to: url)

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())
		try buffer.editor.setText(Self.data("edited\n"))
		#expect(buffer.isDirty)

		// The directory stops accepting writes after the buffer is open: the save fails, the buffer
		// stays dirty and the file on disk is untouched (01-architecture.md, "Lifecycle rules").
		try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: directory.path)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)
		#expect(throws: DocumentIOError.self) {
			try buffer.save()
		}

		#expect(buffer.isDirty)
		#expect(try Data(contentsOf: url) == Self.data("original\n"))
	}

	// MARK: - Buffer model

	@Test func openingAFileSetsEncodingEOLAndReadOnly() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("utf16.txt")
		try (Self.data([0xFF, 0xFE]) + Self.data("one\r\ntwo\r\n").withUTF16LE()).write(to: url)

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())

		#expect(buffer.name == "utf16.txt")
		#expect(buffer.encoding.uniMode == .utf16LE)
		#expect(buffer.encoding.codePage == -1)
		#expect(buffer.eol == .windows)
		#expect(!buffer.isReadOnly)
		#expect(!buffer.isDirty)
		#expect(buffer.windowTitle == "utf16.txt - Tessera")
	}

	@Test func readOnlyFileOpensReadOnlyAndIsNotDirty() throws {
		let directory = try makeTemporaryDirectory()
		defer {
			try? FileManager.default.setAttributes(
				[.posixPermissions: 0o644],
				ofItemAtPath: directory.appendingPathComponent("readonly.txt").path)
			try? FileManager.default.removeItem(at: directory)
		}
		let url = directory.appendingPathComponent("readonly.txt")
		try Self.data("locked\n").write(to: url)
		try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: url.path)

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())

		#expect(buffer.isReadOnly)
		#expect(buffer.editor.isReadOnly)
		#expect(!buffer.isDirty)
		// A read-only document refuses an undoable edit but accepts a load (the M0 contract).
		#expect(throws: EditorError.self) {
			try buffer.editor.setText(Self.data("nope"))
		}
		#expect(buffer.text == Self.data("locked\n"))
	}

	@Test func bufferSaveWritesNotepadPlusBytesAndClearsDirty() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("save-me.txt")
		try Self.data("first\n").write(to: url)

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())
		try buffer.convert(to: .utf8, ansiCodePage: 1252)
		#expect(buffer.isDirty)
		#expect(buffer.encoding.hasBOM)
		try buffer.save()

		#expect(try Data(contentsOf: url) == Self.data([0xEF, 0xBB, 0xBF]) + Self.data("first\n"))
		#expect(!buffer.isDirty)
		#expect(buffer.windowTitle == "save-me.txt - Tessera")
	}

	@Test func convertingToACodePageMarksDirtyAndRoundTrips() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("ansi.txt")
		try Self.data("café\n").write(to: url)

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())
		#expect(buffer.encoding.uniMode == .utf8NoBOM)

		try buffer.convert(to: .ansi, ansiCodePage: 1252)
		#expect(buffer.isDirty)
		try buffer.save()

		// The document becomes UTF-8 text, and save writes it back in the code page:
		// "café\n" in Windows-1252.
		#expect(try Data(contentsOf: url) == Self.data([0x63, 0x61, 0x66, 0xE9, 0x0A]))
	}

	@Test func reopeningASavedUTF16LEFileShowsItsEncodingAndEOL() throws {
		// The acceptance flow of the app itself: write a document as UTF-16 LE with CRLF line
		// breaks through DocumentIO, then open the file again and read the status bar's two labels
		// (setUniModeText and setDisplayFormat, Notepad_plus.cpp:3258-3329).
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("saved.txt")

		let text = Self.data("first line\r\nsecond line\r\n")
		try DocumentIO.save(documentBytes: text, uniMode: .utf16LE, codePage: -1, to: url)
		#expect(try Data(contentsOf: url) == Self.data([0xFF, 0xFE]) + text.withUTF16LE())

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())
		#expect(buffer.encoding.displayName == "UTF-16 LE BOM")
		#expect(buffer.eol.displayName == "Windows (CR LF)")
		#expect(buffer.encoding.codePage == -1)
		#expect(buffer.text == text)
		#expect(!buffer.isDirty)
	}

	@Test func eolConversionRewritesEveryLineBreak() throws {
		let directory = try makeTemporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let url = directory.appendingPathComponent("eol.txt")
		try Self.data("a\r\nb\r\n").write(to: url)

		let buffer = try Buffer.open(url: url, options: NPCLoadOptions())
		buffer.convertEOL(to: .unix)

		#expect(buffer.text == Self.data("a\nb\n"))
		#expect(buffer.eol == .unix)
		#expect(buffer.isDirty)
	}

	// MARK: - Untitled numbering

	@Test func untitledDocumentsTakeTheLowestFreeNumber() throws {
		// nextUntitledNewNumber, Buffer.cpp:1747-1795: collect the visible untitled numbers, then
		// return the lowest number from 1 that is free.
		let workspace = Workspace()
		let first = try workspace.newDocument()
		let second = try workspace.newDocument()
		#expect(first.name == "new 1")
		#expect(second.name == "new 2")
		#expect(first.isUntitled)

		workspace.close(first)
		let third = try workspace.newDocument()
		#expect(third.name == "new 1")

		// With "new 2" and "new 1" open, the next number is 3.
		let fourth = try workspace.newDocument()
		#expect(fourth.name == "new 3")
	}

	@Test func newDocumentDefaultsMatchNotepadPlus() throws {
		let buffer = try Buffer.untitled(number: 1)

		// NewDocDefaultSettings: UTF-8 without BOM, Windows line breaks (Parameters.h:499-500).
		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.encoding.codePage == -1)
		#expect(buffer.eol == .windows)
		#expect(buffer.text.isEmpty)
		#expect(!buffer.isDirty)
	}

	// MARK: - Encoding menu catalogue

	@Test func characterSetsMatchTheEncodingMapperTable() {
		// Every menu label must resolve through Notepad++'s vendored table, and the table must hold
		// exactly the 46 code pages Notepad_plus.rc lists.
		let entries = EncodingCatalog.allEntries
		#expect(entries.count == 46)
		for entry in entries {
			#expect(
				EncodingCatalog.menuIndex(forCodePage: entry.codePage) >= 0,
				"\(entry.label) (\(entry.codePage)) is not in EncodingMapper.cpp")
		}
		#expect(EncodingCatalog.encoding(forMenuIndex: 2) == 1252)  // IDM_FORMAT_WIN_1252
		#expect(EncodingCatalog.encoding(forMenuIndex: 42) == 932)  // IDM_FORMAT_SHIFT_JIS
	}

	@Test func statusBarEncodingNamesMatchNotepadPlus() {
		// setUniModeText, Notepad_plus.cpp:3277-3329.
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
	/// Re-encodes these bytes as UTF-16 without a BOM, in host (little-endian) order.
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
