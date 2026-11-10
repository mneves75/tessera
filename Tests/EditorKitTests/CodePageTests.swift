import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// ENC-CP-1: the code page tables generated from Microsoft's and unicode.org's files, exercised
/// through the NppCore façade. Every test fails if its rule breaks.
@MainActor
struct CodePageTests {
	init() {
		_ = NSApplication.shared
	}

	// MARK: - Helpers

	nonisolated private static let everyCodePage = EncodingCatalog.allEntries.map(\.codePage).sorted()

	private func bytesToUTF8(_ bytes: Data, _ codePage: Int) throws -> Data {
		try NPCEncoding.documentBytes(fromBytes: bytes, codePage: codePage)
	}

	private func utf8ToBytes(_ utf8: Data, _ codePage: Int) throws -> Data {
		try NPCEncoding.bytes(fromDocumentBytes: utf8, codePage: codePage)
	}

	private func assignedBytes(_ codePage: Int) -> [Int] {
		NPCEncoding.assignedBytes(forCodePage: codePage).map { $0 }
	}

	/// `lead << 8 | trail` for every pair the code page assigns, from the generated table.
	private func assignedPairs(_ codePage: Int) -> [Int] {
		let bits = NPCEncoding.assignedPairs(forCodePage: codePage)
		guard bits.count == 8192 else { return [] }
		var pairs: [Int] = []
		bits.withUnsafeBytes { raw in
			let buffer = raw.bindMemory(to: UInt8.self)
			for index in 0..<65536 where (buffer[index / 8] & (1 << (index % 8))) != 0 {
				pairs.append(index)
			}
		}
		return pairs
	}

	// MARK: - Round trips (ENC-CP-1)

	/// The UTF-16 unit a byte sequence becomes, read back from its own conversion: one unit for a
	/// single byte or a DBCS pair in these tables.
	private func unit(of bytes: Data, _ codePage: Int) throws -> Int {
		let utf8 = try bytesToUTF8(bytes, codePage)
		let text = String(decoding: utf8, as: UTF8.self)
		let units = Array(text.utf16)
		#expect(units.count == 1, "code page \(codePage): \(bytes.count) bytes became \(units.count) units")
		return units.isEmpty ? -1 : Int(units[0])
	}

	@Test(arguments: everyCodePage)
	func everyAssignedSingleByteMatchesMicrosoftsWideTable(codePage: Int) throws {
		// MB -> UTF-8 -> MB equals what the code page's own WCTABLE says for the byte's unit. That is
		// exact: a byte whose unit best-fits to another byte must land on that other byte, and every
		// other byte must come back unchanged. No percentage allowance: the exception list is the
		// table's own one-way entries.
		var oneWay = 0
		for byte in assignedBytes(codePage) {
			let raw = Data([UInt8(byte)])
			let tableAnswer = NPCEncoding.bytes(forUnit: UInt16(try unit(of: raw, codePage)), inCodePage: codePage)
			let back = try utf8ToBytes(bytesToUTF8(raw, codePage), codePage)

			#expect(
				back == Data([UInt8(truncatingIfNeeded: tableAnswer)]),
				"code page \(codePage), byte \(byte): the table says \(tableAnswer), the round trip gave \(back.map { $0 })")
			if tableAnswer != byte {
				oneWay += 1
			}
		}
		// Sanity on the data, not an allowance: one-way entries exist but never dominate a page.
		#expect(oneWay * 2 < assignedBytes(codePage).count)
	}

	@Test(arguments: everyCodePage)
	func everyAssignedDBCSPairMatchesMicrosoftsWideTable(codePage: Int) throws {
		let pairs = assignedPairs(codePage)
		guard !pairs.isEmpty else { return }  // single-byte page

		for pair in pairs {
			let raw = Data([UInt8(pair >> 8), UInt8(pair & 0xFF)])
			let unit = try unit(of: raw, codePage)
			let tableAnswer = NPCEncoding.bytes(forUnit: UInt16(unit), inCodePage: codePage)
			let back = try utf8ToBytes(bytesToUTF8(raw, codePage), codePage)

			let expected: Data =
				tableAnswer > 0xFF
					? Data([UInt8((tableAnswer >> 8) & 0xFF), UInt8(tableAnswer & 0xFF)])
					: Data([UInt8(truncatingIfNeeded: tableAnswer)])
			#expect(
				back == expected,
				"code page \(codePage), pair \(String(pair, radix: 16)): the table says \(String(tableAnswer, radix: 16)), the round trip gave \(back.map { String($0, radix: 16) })")
		}
	}

	// MARK: - Named Windows results (ENC-CP-1)

	@Test func windows1252KeepsTheC1ControlsAndBestFits() throws {
		// 0x81 and 0x8D are real Windows-1252 mappings to U+0081 and U+008D (not holes), and the
		// mixed string must save back byte for byte.
		#expect(try bytesToUTF8(Data([0x81]), 1252) == Data("\u{81}".utf8))
		let mixed = Data([0x61, 0x81, 0x62, 0x8D, 0x63])
		#expect(try utf8ToBytes(bytesToUTF8(mixed, 1252), 1252) == mixed)

		// Best fit: U+0100 (Ā) is not in the code page and Windows writes 'A'.
		#expect(try utf8ToBytes(Data("Ā".utf8), 1252) == Data([0x41]))
	}

	@Test func gb2312AndBig5MapTheEuroSign() throws {
		#expect(try bytesToUTF8(Data([0x80]), 936) == Data("€".utf8))
		#expect(try bytesToUTF8(Data([0xA3, 0xE1]), 950) == Data("€".utf8))
	}

	@Test func shiftJISBestFitsAndMapsItsOwnCharacters() throws {
		#expect(try utf8ToBytes(Data("ö".utf8), 932) == Data([0x6F]))
		#expect(try utf8ToBytes(Data("\u{9BBB}".utf8), 932) == Data([0xFC, 0x45]))
		// U+0100 has no record in the pinned bestfit932.txt, so it is unmappable there: the code page's
		// default character (CPINFO field 2, '?') is what Windows would write for a character with no
		// best fit either. See the round B report.
		#expect(try utf8ToBytes(Data("Ā".utf8), 932) == Data([0x3F]))
	}

	@Test func oemAndSingleBytePagesMatchWindows() throws {
		#expect(try bytesToUTF8(Data([0x8B]), 861) == Data("Ð".utf8))
		#expect(try bytesToUTF8(Data([0x98]), 720) == Data("\u{0621}".utf8))
		#expect(try bytesToUTF8(Data([0xE6]), 860) == Data("µ".utf8))
		#expect(try bytesToUTF8(Data([0x95]), 20866) == Data("\u{2219}".utf8))
		#expect(try bytesToUTF8(Data([0xFF]), 28603) == Data("\u{2019}".utf8))
	}

	@Test func cp858AddsTheEuroSignToCp850() throws {
		#expect(try bytesToUTF8(Data([0xD5]), 858) == Data("€".utf8))
		#expect(try utf8ToBytes(Data("€".utf8), 858) == Data([0xD5]))
	}

	@Test func invalidByteSequencesBecomeTheCodePagesDefaultUnit() throws {
		// 932's CPINFO third field is U+30FB (Katakana middle dot); every other code page uses '?'.
		#expect(try bytesToUTF8(Data([0x93, 0x20]), 932) == Data("\u{30FB} ".utf8))

		// GBK assigns every single byte (0x80 is the euro sign, 0xFF is U+F8F5), so an invalid input
		// there is a lead byte with no valid trail: one default unit for the lead, then the space.
		let trail = 0x20
		#expect(
			!NPCEncoding.assignedPairs(forCodePage: 936).isEmpty)
		#expect(try bytesToUTF8(Data([0x81, UInt8(trail)]), 936) == Data("? ".utf8))
	}

	@Test func macCyrillicKeepsDelAndTheControlCharacters() throws {
		// ENC-CP-1: Windows 10007 maps 0x00-0x1F and 0x7F to themselves; the Apple table starts at
		// 0x20 and stops at 0x7E, so without this the generator had DEL load as '?'.
		for byte in [0x00, 0x09, 0x1F, 0x7F] {
			let raw = Data([UInt8(byte)])
			#expect(try bytesToUTF8(raw, 10007) == raw, "byte \(byte)")
			#expect(try utf8ToBytes(raw, 10007) == raw, "byte \(byte)")
		}
		#expect(try bytesToUTF8(Data([0x20]), 10007) == Data(" ".utf8))
	}

	@Test func eucKoreanLeadBytesComeFromTheRange() {
		// EUC-KR's lead bytes are the DBCSRANGE (A1-FE), not "a byte with an assigned trail": the
		// generated table must name every one of them, including the ones with no trail mapping.
		let leads = NPCEncoding.leadBytes(forCodePage: 51949).map { $0 }
		#expect(leads.first == 0xA1)
		#expect(leads.last == 0xFE)
		#expect(leads.count == 0xFE - 0xA1 + 1)
		#expect(!NPCEncoding.isDBCSLeadByte(0xA0, inCodePage: 51949))
		#expect(NPCEncoding.isDBCSLeadByte(0xFE, inCodePage: 51949))
	}

	@Test func anInvalidTrailConsumesOneByteAndTheRestStillDecodes() throws {
		// 51949: AD A1 is an unassigned pair, so AD becomes the default unit and the trail byte is
		// read again as a lead; the two A1 B0 pairs that follow decode as their characters.
		let bytes = Data([0xAD, 0xA1, 0xB0, 0xA1, 0xB0, 0xA2, 0x0A])
		#expect(try bytesToUTF8(bytes, 51949) == Data("?\u{201C}\u{201C}?\n".utf8))

		// The pairs on their own, so the characters above are named rather than inferred.
		#expect(try bytesToUTF8(Data([0xB0, 0xA1]), 51949) == Data("\u{AC00}".utf8))
		#expect(try bytesToUTF8(Data([0xB0, 0xA2]), 51949) == Data("\u{AC01}".utf8))
		#expect(try bytesToUTF8(Data([0xA1, 0xB0]), 51949) == Data("\u{201C}".utf8))
	}

	@Test func isDBCSLeadByteFollowsTheTables() {
		#expect(NPCEncoding.isDBCSLeadByte(0x81, inCodePage: 932))
		#expect(NPCEncoding.isDBCSLeadByte(0xFC, inCodePage: 932))
		#expect(!NPCEncoding.isDBCSLeadByte(0x80, inCodePage: 932))
		#expect(!NPCEncoding.isDBCSLeadByte(0x41, inCodePage: 1252))
		#expect(NPCEncoding.isDBCSLeadByte(0xA1, inCodePage: 51949))
	}

	// MARK: - Carry (ENC-EX-1)

	@Test func gb2312SingleByteEuroSignIsNotCarried() throws {
		// 936's 0x80 is a complete single-byte character, so nothing is left for the next chunk.
		let result = try NPCEncoding.loadBytes(
			Data([0x41, 0x80]), options: loadOptions(detectsEncoding: false, forcedCodePage: 936))
		#expect(result.documentBytes == Data("A€".utf8))
	}

	@Test func aChunkEndingInALeadByteReportsOneUnprocessedByte() throws {
		// The strict conversion fails, and retrying without the last byte succeeds: that byte is the
		// carry (Common.cpp:426-450).
		var notProcessed = 0
		let converted = try #require(
			try NPCEncoding.documentBytes(
				fromChunk: Data([0x61, 0x62, 0x93]), fromCodePage: 932, toCodePage: 65001,
				bytesNotProcessed: &notProcessed))

		#expect(converted == Data("ab".utf8))
		#expect(notProcessed == 1)
	}

	@Test func dbcsCharacterAcrossTheBlockBoundaryDecodesIntact() throws {
		// 131 076 is the block size (Buffer.cpp:56): a lead byte at its last byte and its trail at the
		// first byte of the next block must still be one character.
		var bytes = Data(repeating: 0x61, count: 131_075)
		bytes.append(contentsOf: [0x93, 0xFA])  // 日
		let result = try NPCEncoding.loadBytes(
			bytes, options: loadOptions(detectsEncoding: false, forcedCodePage: 932))
		#expect(result.documentBytes == Data(repeating: 0x61, count: 131_075) + Data("日".utf8))
	}

	// MARK: - Lengths (fix 8 regression, both a single-byte and a DBCS page)

	@Test(arguments: [255, 256, 257, 512], [1252, 932])
	private func conversionsHandleLargeCharacterCounts(characters: Int, codePage: Int) throws {
		let text = String(repeating: "a", count: characters)
		let bytes = try utf8ToBytes(Data(text.utf8), codePage)
		#expect(bytes.count == characters)
		#expect(try bytesToUTF8(bytes, codePage) == Data(text.utf8))

		let wide = try bytesToUTF8(bytes, codePage)
		#expect(try utf8ToBytes(wide, codePage) == bytes)
	}

	// MARK: - Helpers

	private func loadOptions(detectsEncoding: Bool, forcedCodePage: Int) -> NPCLoadOptions {
		let options = NPCLoadOptions()
		options.detectsEncoding = detectsEncoding
		options.forcedCodePage = forcedCodePage
		return options
	}
}
