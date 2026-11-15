import AppKit
import Foundation
import NppCore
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
	init() {
		// Scintilla's Cocoa view asks AppKit for cursors while it initialises, and NSCursor is nil
		// until an NSApplication exists. Tests own that setup; the library does not do it for them.
		_ = NSApplication.shared
	}

	private func makeEditor() throws -> Editor {
		try #require(Editor())
	}

	// MARK: - Lexer catalogue

	@Test func lexerCatalogueHasCppAndTheUserDefinedLanguageLexer() throws {
		let names = Editor.lexerNames
		#expect(names.contains("cpp"))
		let userDefined = try userDefinedLexerName()
		#expect(names.contains(userDefined))
		#expect(names.contains { $0 == userDefined })
	}

	@Test func unknownLexerIsRejected() throws {
		let view = try #require(try makeEditor().view as? NPEEditorView)
		#expect(throws: (any Error).self) {
			try view.setLexerNamed("no-such-lexer")
		}
	}

	private static var lightStyles: NPCLanguageStyles {
		LanguageStyles.load(from: TestSupport.modelsDirectory).styles(for: .light)
	}

	// MARK: - Styling

	@Test func cppLexerStylesKeywordButNotIdentifier() throws {
		let editor = try makeEditor()
		try editor.setText(Data("return x;".utf8))
		try Self.lightStyles.apply(language: "cpp", to: editor.engineView)
		editor.colourise()

		#expect(editor.style(at: 0) == Sci.SCE_C_WORD)
		#expect(editor.style(at: 7) != Sci.SCE_C_WORD)
	}

	// MARK: - Font

	/// The model's Courier New becomes Menlo (STYLE-FONT-1), which is monospaced.
	@Test func defaultFontIsMonospaced() throws {
		let editor = try makeEditor()
		try Self.lightStyles.apply(language: "normal", to: editor.engineView)

		let narrow = textWidth(of: "iiiiiiiiii", in: editor)
		let wide = textWidth(of: "MMMMMMMMMM", in: editor)

		#expect(narrow > 0)
		#expect(narrow == wide)
	}

	private func textWidth(of text: String, in editor: Editor) -> Int {
		text.withCString { pointer in
			editor.send(
				Sci.SCI_TEXTWIDTH, wParam: Sci.STYLE_DEFAULT, lParam: Int(bitPattern: pointer))
		}
	}

	// MARK: - Constants

	@Test func constantsMatchTheVendoredHeaders() {
		// Notepad++ edits Scintilla.h directly, so these are absent from Scintilla.iface.
		#expect(Sci.KEYWORDSET_MAX == 30)
		#expect(Sci.SCI_GETBOOSTREGEXERRMSG == 5000)
		#expect(Sci.SCN_FOLDINGSTATECHANGED == 2081)
		#expect(Sci.INDIC_EXPLORERLINK == 23)
		#expect(Sci.SC_SEARCHRESULT_LINEBUFFERMAXLENGTH == 2048)
		#expect(Sci.SCFIND_REGEXP_SKIPCRLFASONE == 0x0800_0000)
		// Lexer identifiers come from SciLexer.h.
		#expect(Sci.SCLEX_CPP == 3)
		#expect(Sci.SCLEX_USER == 152)
		// Ordinary messages must still be right.
		#expect(Sci.SCI_SETTEXT == 2181)
		#expect(Sci.SCE_C_WORD == 5)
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

	// MARK: - Boost.Regex

	@Test func boostRegexSupportsLookbehind() throws {
		let editor = try makeEditor()
		try editor.setText(Data("ab".utf8))
		#expect(try editor.regexSearch("(?<=a)b", matchCase: true) == 1..<2)
	}

	@Test func boostRegexSupportsKeepOperator() throws {
		let editor = try makeEditor()
		try editor.setText(Data("foo=bar".utf8))
		#expect(try editor.regexSearch("foo=\\Kbar", matchCase: true) == 4..<7)
	}

	@Test func boostRegexMatchesAcrossLineBreaks() throws {
		let editor = try makeEditor()
		try editor.setText(Data("a\nb".utf8))
		#expect(try editor.regexSearch("a\\r?\\nb", matchCase: true) == 0..<3)
	}

	@Test func invalidPatternReportsTheBoostMessage() throws {
		let editor = try makeEditor()
		try editor.setText(Data("ab".utf8))
		do {
			let match = try editor.regexSearch("(", matchCase: false)
			Issue.record("Expected a BoostRegexError, got \(String(describing: match))")
		} catch let error as BoostRegexError {
			#expect(!error.message.isEmpty)
		}
	}

	@Test func unmatchedSearchReturnsNil() throws {
		let editor = try makeEditor()
		try editor.setText(Data("abc".utf8))
		#expect(try editor.regexSearch("zzz", matchCase: false) == nil)
	}

	@Test func matchCaseIsHonoured() throws {
		let editor = try makeEditor()
		try editor.setText(Data("abAB".utf8))
		#expect(try editor.regexSearch("ab", matchCase: true) == 0..<2)
		#expect(try editor.regexSearch("ab", matchCase: false, in: 2..<4) == 2..<4)
	}

	@Test func emptyPatternIsRejected() throws {
		let editor = try makeEditor()
		try editor.setText(Data("abc".utf8))
		#expect(throws: EditorError.emptyPattern) {
			try editor.regexSearch("", matchCase: false)
		}
	}

	@Test func outOfRangeSearchIsRejected() throws {
		let editor = try makeEditor()
		try editor.setText(Data("abc".utf8))
		#expect(throws: EditorError.invalidRange(start: 0, end: 99, length: 3)) {
			try editor.regexSearch("a", matchCase: false, in: 0..<99)
		}
	}

	@Test func targetIsRestoredAfterAnInvalidPattern() throws {
		let editor = try makeEditor()
		try editor.setText(Data("foo=bar".utf8))
		editor.send(Sci.SCI_SETTARGETRANGE, wParam: 2, lParam: 5)

		#expect(throws: BoostRegexError.self) {
			try editor.regexSearch("(", matchCase: false)
		}
		// Upstream leaves the target on the -2 the Boost wrapper returns (Editor.cxx:4430).
		#expect(editor.send(Sci.SCI_GETTARGETSTART) == 2)
		#expect(editor.send(Sci.SCI_GETTARGETEND) == 5)
	}

	@Test func engineStatusIsClearedAroundASearch() throws {
		let editor = try makeEditor()
		try editor.setText(Data("ab".utf8))
		editor.send(Sci.SCI_SETSTATUS, wParam: Sci.SC_STATUS_FAILURE)

		#expect(try editor.regexSearch("a", matchCase: false) == 0..<1)
		#expect(editor.send(Sci.SCI_GETSTATUS) == Sci.SC_STATUS_OK)
	}

	@Test func engineFailureMappingDistinguishesAStatus() {
		#expect(Editor.engineFailure(forStatus: Sci.SC_STATUS_OK) == nil)
		#expect(Editor.engineFailure(forStatus: Sci.SC_STATUS_FAILURE) == .engineFailure(status: 1))
		#expect(Editor.engineFailure(forStatus: Sci.SC_STATUS_BADALLOC) == .engineFailure(status: 2))
	}

	@Test func boostErrorTextIsServedThroughMessage5000() throws {
		let editor = try makeEditor()
		try editor.setText(Data("ab".utf8))
		let thrown: BoostRegexError
		do {
			_ = try editor.regexSearch("(", matchCase: false)
			Issue.record("Expected a BoostRegexError")
			return
		} catch let error as BoostRegexError {
			thrown = error
		}

		// lParam 0 reports the required size, including the terminator.
		let needed = editor.send(Sci.SCI_GETBOOSTREGEXERRMSG, wParam: 0, lParam: 0)
		#expect(needed > 1)

		var buffer = [CChar](repeating: 0, count: needed + 8)
		let copied = buffer.withUnsafeMutableBufferPointer { pointer in
			editor.send(
				Sci.SCI_GETBOOSTREGEXERRMSG, wParam: needed,
				lParam: Int(bitPattern: pointer.baseAddress))
		}
		#expect(copied == needed - 1)

		let text = String(
			decoding: buffer.prefix(while: { $0 != 0 }).map { UInt8(bitPattern: $0) }, as: UTF8.self)
		#expect(!text.isEmpty)
		#expect(text == thrown.message)
	}

	// MARK: - Caret

	/// The styles file's *Caret colour* (8000FF in stylers.model.xml) reaches the view as a COLORREF.
	@Test func caretColourComesFromTheStylesFile() throws {
		let editor = try makeEditor()
		try Self.lightStyles.applyGlobalStyles(to: editor.engineView)
		// COLORREF is 0x00BBGGRR, so 0x8000FF arrives as 0xFF0080.
		#expect(editor.send(Sci.SCI_GETCARETFORE) == 0xFF0080)
	}

	// MARK: - Document loading

	@Test func loadDocumentDiscardsUndoAndMovesTheSavePoint() throws {
		let editor = try makeEditor()
		try editor.setText(Data("typed by the user".utf8))
		#expect(editor.send(Sci.SCI_CANUNDO) != 0)

		try editor.loadDocument(Data("from disk".utf8))

		#expect(String(decoding: editor.text, as: UTF8.self) == "from disk")
		#expect(editor.send(Sci.SCI_CANUNDO) == 0)
		#expect(editor.send(Sci.SCI_GETMODIFY) == 0)
	}

	@Test func loadDocumentWorksOnAReadOnlyDocument() throws {
		let editor = try makeEditor()
		editor.isReadOnly = true

		try editor.loadDocument(Data("read only content".utf8))

		#expect(String(decoding: editor.text, as: UTF8.self) == "read only content")
		#expect(editor.isReadOnly)
	}

	@Test func setTextRefusesAReadOnlyDocument() throws {
		let editor = try makeEditor()
		try editor.loadDocument(Data("original".utf8))
		editor.isReadOnly = true

		#expect(throws: EditorError.documentIsReadOnly) {
			try editor.setText(Data("changed".utf8))
		}
		#expect(String(decoding: editor.text, as: UTF8.self) == "original")
	}


	@Test func aFailedLoadIsReportedAndNeverLooksLikeASuccessfulOne() throws {
		let editor = try makeEditor()
		try editor.setText(Data("kept\n".utf8))

		// The engine reports a failed append: the document is left truncated, and the load must say
		// so instead of returning a clean, empty document (SCI_GETSTATUS, Editor.cxx:2276-2290).
		NPETestRefuseNextDocumentLoad()
		#expect(throws: EditorError.self) {
			try editor.loadDocument(Data("lost\n".utf8))
		}
		#expect(editor.text.isEmpty)
	}

	@Test func aRefusedLoadReportsTheEnginesOwnStatus() throws {
		let editor = try makeEditor()
		try editor.setText(Data("kept\n".utf8))

		// The refusal is injected into the engine's own status (SCI_SETSTATUS), so the code the load
		// reports comes back through the one status path (SCI_GETSTATUS) instead of being assigned
		// locally: a load that failed must carry the engine's own code (Editor.cxx:2276-2290).
		NPETestRefuseNextDocumentLoad()
		do {
			try editor.loadDocument(Data("lost\n".utf8))
			Issue.record("the refused load did not throw")
		} catch let failure as EditorError {
			#expect(failure == .engineFailure(status: Int(Sci.SC_STATUS_FAILURE)))
		}
		#expect(Int(Sci.SC_STATUS_FAILURE) != Sci.SC_STATUS_OK)
		#expect(editor.text.isEmpty)
	}

	@Test func documentPointerMessagesAreNotReachableFromSwift() throws {
		// AGENTS.md: no Scintilla pointer crosses into Swift. A live document has a non-zero
		// pointer, and the façade refuses the message that would hand it over.
		let editor = try makeEditor()
		try editor.setText(Data("content\n".utf8))

		#expect(editor.send(Sci.SCI_GETDOCPOINTER) == 0)
		#expect(editor.send(Sci.SCI_SETDOCPOINTER, lParam: 1) == 0)
		#expect(editor.send(Sci.SCI_ADDREFDOCUMENT, lParam: 1) == 0)
		#expect(editor.send(Sci.SCI_RELEASEDOCUMENT, lParam: 1) == 0)

		// The refused messages left the document alone.
		#expect(editor.text == Data("content\n".utf8))
	}

	@Test func everyMessageThatHandsOutAnEnginePointerIsRefusedFromSwift() throws {
		let editor = try makeEditor()
		try editor.setText(Data("kept\n".utf8))

		// `Scintilla.iface` declares these as `pointer`: the backend object, a function pointer, the
		// document, the document's own text buffer, a range inside it, and the lexer's private call.
		// None of them may cross into Swift (AGENTS.md, ADR 0004): a document is created, shown and
		// released through the typed entry points, and a lexer is installed by name.
		#expect(editor.send(Sci.SCI_GETDIRECTFUNCTION) == 0)
		#expect(editor.send(Sci.SCI_GETDIRECTSTATUSFUNCTION) == 0)
		#expect(editor.send(Sci.SCI_GETDIRECTPOINTER) == 0)
		#expect(editor.send(Sci.SCI_GETDOCPOINTER) == 0)
		#expect(editor.send(Sci.SCI_SETDOCPOINTER, lParam: 1) == 0)
		#expect(editor.send(Sci.SCI_ADDREFDOCUMENT, lParam: 1) == 0)
		#expect(editor.send(Sci.SCI_RELEASEDOCUMENT, lParam: 1) == 0)
		#expect(editor.send(Sci.SCI_GETCHARACTERPOINTER) == 0)
		#expect(editor.send(Sci.SCI_GETRANGEPOINTER, wParam: 0, lParam: 0) == 0)

		// Refusing is not a mutation: the document and the messages that carry counted text or plain
		// scalars still work, which is what the command layer and the search path need.
		#expect(editor.text == Data("kept\n".utf8))
		#expect(editor.send(Sci.SCI_GETLENGTH) == 5)
		let added = Data("plus\n".utf8)
		added.withUnsafeBytes { bytes in
			_ = editor.send(
				Sci.SCI_APPENDTEXT, wParam: added.count, lParam: Int(bitPattern: bytes.baseAddress))
		}
		#expect(editor.text == Data("kept\nplus\n".utf8))
		editor.send(Sci.SCI_SETTARGETRANGE, wParam: 0, lParam: 4)
		#expect(editor.send(Sci.SCI_GETTARGETSTART) == 0)
		#expect(editor.send(Sci.SCI_GETTARGETEND) == 4)
	}

	/// The list of refused messages must cover the whole pointer surface of the pinned interface, so
	/// a new Scintilla release or a forgotten message cannot quietly reopen the hole. Reading the
	/// declaration is how upstream states which parameters and results are pointers.
	@Test func theRefusedMessagesCoverEveryPointerDeclarationInThePinnedInterface() throws {
		let root = packageRoot()
		func read(_ path: String) throws -> String {
			try String(contentsOf: root.appendingPathComponent(path), encoding: .utf8)
		}

		// Message number -> SCI_* name, from the header Swift's constants are generated from.
		var names: [Int: String] = [:]
		for line in try read("Sources/NppEngine/scintilla/include/Scintilla.h").split(
			whereSeparator: \.isNewline)
		{
			let parts = line.split(separator: " ")
			guard parts.count >= 3, parts[0] == "#define", parts[1].hasPrefix("SCI_"),
				let number = Int(parts[2])
			else { continue }
			names[number] = String(parts[1])
		}

		// Every declaration that mentions a pointer, in the interface Notepad++ pins.
		var pointerNumbers: Set<Int> = []
		for line in try read("Sources/NppEngine/scintilla/include/Scintilla.iface").split(
			whereSeparator: \.isNewline)
		{
			guard !line.hasPrefix("#"), line.contains("pointer"),
				let equals = line.firstIndex(of: "="), let open = line.firstIndex(of: "("),
				let number = Int(line[line.index(after: equals)..<open])
			else { continue }
			pointerNumbers.insert(number)
		}
		// 2184, 2772, 2185, 2357, 2358, 2375, 2376, 2377, 2520, 2643, 2632, 4013 and 4033 today;
		// the count guards the parse itself, so an empty list cannot pass.
		#expect(pointerNumbers.count >= 13)

		// The names the façade refuses, read out of its one list.
		let bridge = try read("Sources/NppEngine/bridge/NPEEditorView.mm")
		let marker = "NPEUnsafePointerMessages[] = {"
		let start = try #require(bridge.range(of: marker))
		let rest = bridge[start.upperBound...]
		let end = try #require(rest.range(of: "};"))
		let refused = Set(
			rest[..<end.lowerBound].split(whereSeparator: { !($0.isLetter || $0.isNumber || $0 == "_") })
				.map(String.init))

		for number in pointerNumbers.sorted() {
			let name = try #require(names[number], "no SCI_* macro for message \(number)")
			#expect(refused.contains(name), "\(name) (\(number)) is not in the refusal list")
		}
	}

	@Test func everyDocumentIsCreatedWithLargePositionsAndOnlyLargeFilesWithoutStyles() throws {
		// Buffer.cpp:1000-1004 and Buffer.cpp:1804: every document gets 64-bit positions, and a file
		// past the large-file threshold also goes without a style array.
		let editor = try makeEditor()
		let ordinary = try editor.createDocument()
		#expect(editor.attach(ordinary))
		#expect(editor.send(Sci.SCI_GETDOCUMENTOPTIONS) == Sci.SC_DOCUMENTOPTION_TEXT_LARGE)

		let large = try editor.createDocument(largeFile: true)
		#expect(editor.attach(large))
		#expect(
			editor.send(Sci.SCI_GETDOCUMENTOPTIONS)
				== (Sci.SC_DOCUMENTOPTION_STYLES_NONE | Sci.SC_DOCUMENTOPTION_TEXT_LARGE))

		editor.release(ordinary)
		editor.release(large)
		#expect(ordinary.isReleased)
		#expect(large.isReleased)
	}

	@Test func aReleasedDocumentIsRefusedByTheView() throws {
		let editor = try makeEditor()
		let document = try editor.createDocument()
		try editor.loadDocument(Data("shown\n".utf8))
		#expect(editor.attach(document))
		editor.release(document)

		// The document's Scintilla reference is gone; showing it again would be a dangling pointer.
		#expect(!editor.attach(document))
	}

	@Test func documentRoundTripsUTF8Bytes() throws {
		let source = "olá — 漢字\nsecond line"
		let editor = try makeEditor()
		try editor.setText(Data(source.utf8))
		#expect(String(decoding: editor.text, as: UTF8.self) == source)
	}

	@Test func documentRoundTripsEmbeddedNULBytes() throws {
		let bytes = Data([0x61, 0x00, 0x62, 0x0A])
		let editor = try makeEditor()
		try editor.setText(bytes)
		#expect(editor.text == bytes)
	}

	@Test func engineNotificationsReachTheDelegate() throws {
		let editor = try makeEditor()
		var codes: [Int] = []
		editor.onNotification = { codes.append($0.code) }

		try editor.setText(Data("hello".utf8))

		#expect(codes.contains(Sci.SCN_MODIFIED))
	}

	// MARK: - _itoa shim

	@Test func itoaMatchesMSVCBehaviour() {
		#expect(itoa(0, radix: 10) == "0")
		#expect(itoa(7, radix: 10) == "7")
		#expect(itoa(123, radix: 10) == "123")
		#expect(itoa(-5, radix: 10) == "-5")
		#expect(itoa(-5, radix: 16) == "fffffffb")
		#expect(itoa(Int32.min, radix: 10) == "-2147483648")
		#expect(itoa(Int32.min, radix: 16) == "80000000")
		#expect(itoa(255, radix: 2) == "11111111")
		#expect(itoa(35, radix: 36) == "z")
	}

	@Test func itoaRejectsWhatDoesNotFit() {
		// "-5" needs three bytes including the terminator, so two cannot hold it.
		var buffer = [CChar](repeating: 0, count: 2)
		let written = buffer.withUnsafeMutableBufferPointer { pointer in
			NPETestItoa(-5, 10, pointer.baseAddress, Int32(pointer.count))
		}
		#expect(written == -1)
		// An unsupported radix fails instead of writing an unterminated buffer.
		let invalidRadix = buffer.withUnsafeMutableBufferPointer { pointer in
			NPETestItoa(5, 1, pointer.baseAddress, Int32(pointer.count))
		}
		#expect(invalidRadix == -1)
	}

	/// Runs the shim through the test entry point and returns the text it produced.
	private func itoa(_ value: Int32, radix: Int32) -> String? {
		var buffer = [CChar](repeating: 0, count: 40)
		let written = buffer.withUnsafeMutableBufferPointer { pointer in
			NPETestItoa(value, radix, pointer.baseAddress, Int32(pointer.count))
		}
		guard written >= 0 else {
			return nil
		}
		return String(
			decoding: buffer.prefix(Int(written)).map { UInt8(bitPattern: $0) }, as: UTF8.self)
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
