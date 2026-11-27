import Foundation
import Testing

@testable import EditorKit

/// The bundle's document types: fixture MAC-03 of docs/spec/12-macos-integration.md — Tessera appears
/// in Finder's Open With for any file and is the default for none.
struct BundleTests {
	private static var repository: URL {
		URL(fileURLWithPath: #filePath)
			.deletingLastPathComponent()  // EditorKitTests
			.deletingLastPathComponent()  // Tests
			.deletingLastPathComponent()  // repository root
	}

	@Test func everyFileOpensWithTesseraButNothingOpensInItByDefault() throws {
		let data = try Data(contentsOf: Self.repository.appendingPathComponent("Info.plist.in"))
		let plist = try #require(
			try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
		let documentTypes = try #require(plist["CFBundleDocumentTypes"] as? [[String: Any]])
		#expect(!documentTypes.isEmpty)

		// public.data with role Editor and rank Alternate: Finder offers Tessera for any file, and
		// LaunchServices never prefers it over the app a file already belongs to.
		let anyFile = try #require(
			documentTypes.first { type in
				(type["LSItemContentTypes"] as? [String])?.contains("public.data") == true
			})
		#expect(anyFile["CFBundleTypeRole"] as? String == "Editor")
		#expect(anyFile["LSHandlerRank"] as? String == "Alternate")

		// Rank Owner would make Tessera the default for a type nobody asked it to own.
		#expect(
			documentTypes.allSatisfy { $0["LSHandlerRank"] as? String != "Owner" },
			"a document type claims LSHandlerRank Owner")
	}
}
