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

	@Test(arguments: everyCodePage)
	func everyAssignedSingleByteRoundTrips(codePage: Int) throws {
		// MB -> UTF-8 -> MB is identical for every assigned byte, except where Microsoft's own
		// WCTABLE sends the byte's unit to a different byte. That exception set is computed from the
		// tables here, not hard-coded: a byte whose unit does not come back is allowed only when
		// converting the result once more is stable (the mapping is one-way, not broken).
		var exceptions: [Int] = []
		for byte in assignedBytes(codePage) {
			let raw = Data([UInt8(byte)])
			let back = try utf8ToBytes(bytesToUTF8(raw, codePage), codePage)
			if back == raw {
				continue
			}
			exceptions.append(byte)
			let again = try utf8ToBytes(bytesToUTF8(back, codePage), codePage)
			#expect(again == back, "code page \(codePage), byte \(byte): the mapping is not stable")
		}
		// A one-way best-fit mapping is rare; a page where most bytes fail means the table is wrong.
		#expect(exceptions.count * 4 < assignedBytes(codePage).count)
	}

	@Test(arguments: everyCodePage)
	func everyAssignedDBCSPairRoundTrips(codePage: Int) throws {
		let pairs = assignedPairs(codePage)
		guard !pairs.isEmpty else { return }  // single-byte page

		var raw = Data()
		for pair in pairs {
			raw.append(UInt8(pair >> 8))
			raw.append(UInt8(pair & 0xFF))
		}
		let back = try utf8ToBytes(bytesToUTF8(raw, codePage), codePage)

		if back == raw {
			return
		}
		// Localise: only pairs whose unit maps to another pair may differ, and those must be stable.
		#expect(back.count == raw.count, "code page \(codePage): the round trip changed the length")
		var differing = 0
		for index in stride(from: 0, to: min(back.count, raw.count), by: 2) {
			let original = raw.subdata(in: index..<(index + 2))
			let converted = back.subdata(in: index..<(index + 2))
			guard original != converted else { continue }
			differing += 1
			let again = try utf8ToBytes(bytesToUTF8(converted, codePage), codePage)
			#expect(again == converted, "code page \(codePage), pair \(index / 2): not stable")
		}
		#expect(differing * 10 < pairs.count, "code page \(codePage): \(differing) of \(pairs.count) pairs do not round trip")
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
