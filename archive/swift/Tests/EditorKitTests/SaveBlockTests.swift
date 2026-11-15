import Foundation
import NppCore
import Testing

@testable import EditorKit

/// The save-side conversion loop: `WcharMbcsConvertor::encode` over 128 KiB + 4 blocks with an
/// incomplete multibyte character carried into the next block (Buffer.cpp:1623-1638, and
/// `convertBytes` in NPCEncoding.mm). A mutation that stops after the first block passes every
/// other test, so these put a multi-byte character on the boundary itself.
struct SaveBlockTests {
	/// One code page and the character its save must keep whole across a block boundary.
	private struct Case: Sendable {
		let codePage: Int
		let character: String
	}

	private static let codePages = [
		Case(codePage: 1252, character: "é"),  // 1 byte in the code page, 2 in the document
		Case(codePage: 932, character: "日"),  // 2 bytes in the code page, 3 in the document
	]

	/// Buffer.cpp:56, the size the save loop cuts at.
	private static let blockSize = 128 * 1024 + 4

	private static func data(_ string: String) -> Data {
		Data(string.utf8)
	}

	/// A document whose character starts `offset` bytes before the block boundary: -1 leaves the
	/// character's first byte as the block's last, 0 starts it on the next block, -2 ends it exactly
	/// at the boundary.
	private func document(_ character: String, atBoundary offset: Int) -> Data {
		Data(repeating: 0x61, count: Self.blockSize + offset)
			+ Self.data(character) + Self.data("tail\n")
	}

	// MARK: - Code page saves

	@Test(arguments: codePages, [-2, -1, 0])
	private func aCharacterOnTheSaveBlockBoundarySurvives(testCase: Case, offset: Int) throws {
		let document = document(testCase.character, atBoundary: offset)
		let fileBytes = try NPCEncoding.fileBytes(
			forDocument: document, uniMode: .utf8NoBOM, codePage: testCase.codePage)
		let reloaded = try NPCEncoding.documentBytes(fromBytes: fileBytes, codePage: testCase.codePage)

		#expect(reloaded == document, "code page \(testCase.codePage), offset \(offset)")
	}

	@Test(arguments: codePages)
	private func aFourHundredKilobyteDocumentRoundTrips(testCase: Case) throws {
		// Several block boundaries, each one eventually landing inside a character.
		var document = Data()
		while document.count < 400_000 {
			document.append(Data(repeating: 0x61, count: 7))
			document.append(Self.data(testCase.character))
		}

		let fileBytes = try NPCEncoding.fileBytes(
			forDocument: document, uniMode: .utf8NoBOM, codePage: testCase.codePage)
		#expect(fileBytes.count > 2 * Self.blockSize)
		#expect(
			try NPCEncoding.documentBytes(fromBytes: fileBytes, codePage: testCase.codePage)
				== document)
	}

	// MARK: - UTF-16 saves

	@Test(arguments: ["é", "日", "😀"], [-2, -1, 0])
	private func utf16BESaveKeepsACharacterOnTheBoundary(character: String, offset: Int) throws {
		let document = document(character, atBoundary: offset)
		let fileBytes = try NPCEncoding.fileBytes(
			forDocument: document, uniMode: .utf16BE, codePage: -1)

		// The BOM the mode adds, then the load's own detection turns it back into UTF-8.
		#expect(fileBytes.prefix(2) == Data([0xFE, 0xFF]))
		let loaded = try NPCEncoding.loadBytes(fileBytes, options: NPCLoadOptions())
		#expect(loaded.uniMode == UniMode.utf16BE.facadeValue)
		#expect(loaded.documentBytes == document, "character \(character), offset \(offset)")
	}

	@Test func aFourHundredKilobyteDocumentRoundTripsAsUTF16BE() throws {
		var document = Data()
		while document.count < 400_000 {
			document.append(Data(repeating: 0x61, count: 7))
			document.append(Self.data("😀"))
		}

		let fileBytes = try NPCEncoding.fileBytes(
			forDocument: document, uniMode: .utf16BE, codePage: -1)
		#expect(fileBytes.count > 2 * Self.blockSize)
		let loaded = try NPCEncoding.loadBytes(fileBytes, options: NPCLoadOptions())
		#expect(loaded.documentBytes == document)
	}
}
