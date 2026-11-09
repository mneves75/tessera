import Foundation
import NppEngine
import Testing

@testable import EditorKit

/// The absolute path of this checkout, so tests can read pristine upstream sources.
private func packageRoot() -> URL {
	URL(fileURLWithPath: #filePath)
		.deletingLastPathComponent()  // EditorKitTests
		.deletingLastPathComponent()  // Tests
		.deletingLastPathComponent()  // repository root
}

@MainActor
struct EngineTests {
	@Test func lexerCatalogueHasCppAndTheUserDefinedLanguageLexer() throws {
		let names = Editor.lexerNames
		#expect(names.contains("cpp"))
		let userDefined = try userDefinedLexerName()
		#expect(names.contains(userDefined))
	}

	@Test func cppLexerStylesKeywordButNotIdentifier() throws {
		let editor = Editor()
		editor.setText(Data("int x;".utf8))
		try editor.setLexer("cpp")
		editor.setKeywords(["int"], forList: 0)
		editor.colourise()

		#expect(editor.style(at: 0) == Sci.SCE_C_WORD)
		#expect(editor.style(at: 4) != Sci.SCE_C_WORD)
	}

	@Test func boostRegexSupportsLookbehind() throws {
		let editor = Editor()
		editor.setText(Data("ab".utf8))
		#expect(try editor.regexSearch("(?<=a)b") == 1..<2)
	}

	@Test func boostRegexSupportsKeepOperator() throws {
		let editor = Editor()
		editor.setText(Data("foo=bar".utf8))
		#expect(try editor.regexSearch("foo=\\Kbar") == 4..<7)
	}

	@Test func boostRegexMatchesAcrossLineBreaks() throws {
		let editor = Editor()
		editor.setText(Data("a\nb".utf8))
		#expect(try editor.regexSearch("a\\r?\\nb") == 0..<3)
	}

	@Test func invalidPatternReportsTheBoostMessage() throws {
		let editor = Editor()
		editor.setText(Data("ab".utf8))
		do {
			let match = try editor.regexSearch("(")
			Issue.record("Expected a BoostRegexError, got \(String(describing: match))")
		} catch let error as BoostRegexError {
			#expect(!error.message.isEmpty)
		}
	}

	@Test func unmatchedSearchReturnsNil() throws {
		let editor = Editor()
		editor.setText(Data("abc".utf8))
		#expect(try editor.regexSearch("zzz") == nil)
	}

	@Test func unknownLexerIsRejected() throws {
		let editor = Editor()
		#expect(throws: EditorError.self) {
			try editor.setLexer("no-such-lexer")
		}
	}

	@Test func engineNotificationsReachTheDelegate() throws {
		let editor = Editor()
		var codes: [Int] = []
		editor.onNotification = { codes.append($0.code) }

		editor.setText(Data("hello".utf8))

		#expect(codes.contains(Sci.SCN_MODIFIED))
	}

	@Test func documentRoundTripsUTF8Bytes() throws {
		let source = "olá — 漢字\nsecond line"
		let editor = Editor()
		editor.setText(Data(source.utf8))
		#expect(String(decoding: editor.text, as: UTF8.self) == source)
	}

	@Test func documentRoundTripsEmbeddedNULBytes() throws {
		let bytes = Data([0x61, 0x00, 0x62, 0x0A])
		let editor = Editor()
		editor.setText(bytes)
		#expect(editor.text == bytes)
	}

	@Test func sciConstantsMatchAGeneratedFile() throws {
		let root = packageRoot()
		let temporary = FileManager.default.temporaryDirectory
			.appendingPathComponent("SciConstants-\(UUID().uuidString).swift")
		defer { try? FileManager.default.removeItem(at: temporary) }

		let process = Process()
		process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
		process.arguments = [
			"swift", root.appendingPathComponent("tools/gen-sci-constants.swift").path,
			"--output", temporary.path,
		]
		process.currentDirectoryURL = root
		let output = Pipe()
		process.standardOutput = output
		process.standardError = output
		try process.run()
		process.waitUntilExit()

		#expect(process.terminationStatus == 0)
		let generated = (try? Data(contentsOf: temporary)) ?? Data()
		let checkedIn =
			(try? Data(contentsOf: root.appendingPathComponent("Sources/EditorKit/SciConstants.swift")))
			?? Data()
		if generated != checkedIn {
			Issue.record(
				"SciConstants.swift is out of date: run `swift tools/gen-sci-constants.swift` (generated \(generated.count) bytes, checked in \(checkedIn.count) bytes)")
		}
	}
}

/// Reads the lexer name out of LexUser.cxx's LexerModule, so the test follows upstream rather than
/// a hard-coded string.
private func userDefinedLexerName() throws -> String {
	let source = packageRoot()
		.appendingPathComponent("Sources/NppEngine/lexilla/lexers/LexUser.cxx")
	let text = try String(contentsOf: source, encoding: .utf8)
	guard
		let line = text.split(separator: "\n").first(where: {
			$0.contains("LexerModule lmUserDefine(")
		})
	else {
		throw LexUserTestError.moduleNotFound
	}
	let quoted = line.split(separator: "\"", omittingEmptySubsequences: false)
	guard quoted.count >= 3 else {
		throw LexUserTestError.nameNotFound
	}
	return String(quoted[1])
}

private enum LexUserTestError: Error {
	case moduleNotFound
	case nameNotFound
}
