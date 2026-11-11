import AppKit
import Foundation
import NppEngine
import Testing

@testable import EditorKit

/// The workspace takes each file's language and colours from Notepad++'s model files through the
/// extracted lexer setup (M4a T2, ADR 0009; LANG-*, STYLE-APPEAR-1, ui-chrome slice 2d).
@MainActor
struct LanguageAdoptionTests {
	init() {
		_ = NSApplication.shared
	}

	private func open(_ text: String, as name: String, in directory: URL, workspace: Workspace) async throws
		-> Buffer
	{
		let url = try TestSupport.write(text, to: name, in: directory)
		return try #require(await workspace.open(url: url))
	}

	/// The UTF-8 offset of `needle` in the pane's document.
	private func offset(of needle: String, in editor: Editor) throws -> Int {
		let text = String(decoding: editor.text, as: UTF8.self)
		let range = try #require(text.range(of: needle), "\(needle) is not in the document")
		return text.utf8.distance(from: text.startIndex, to: range.lowerBound)
	}

	private static func colorRef(_ rgb: Int) -> Int {
		((rgb >> 16) & 0xFF) | (rgb & 0xFF00) | ((rgb & 0xFF) << 16)
	}

	// MARK: - Opening a file

	/// One file per language with the position of a keyword or string in it.
	private static let samples: [(name: String, text: String, language: String, probe: String)] = [
		("script.py", "def area(r):\n    return 3.14 * r * r\n", "python", "def"),
		("data.json", "{\n  \"name\": \"tessera\",\n  \"size\": 3\n}\n", "json", "\"name\""),
		("run.sh", "if [ -n \"$1\" ]; then\n  echo \"hi\"\nfi\n", "bash", "if"),
		("feed.xml", "<?xml version=\"1.0\"?>\n<feed lang=\"en\">text</feed>\n", "xml", "feed"),
		("query.sql", "SELECT name FROM users WHERE id = 1;\n", "sql", "SELECT"),
		("main.cpp", "int main() {\n\treturn 0;\n}\n", "cpp", "return"),
	]

	/// Each file gets its language from its extension, and its keyword or string a style of its own
	/// whose colour is not the Default Style's, in both appearances.
	@Test(arguments: [Appearance.light, .dark])
	func eachLanguageIsColouredInTheView(appearance: Appearance) async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		workspace.appearance = appearance
		for sample in Self.samples {
			let buffer = try await open(sample.text, as: sample.name, in: directory, workspace: workspace)
			#expect(buffer.languageName == sample.language, "\(sample.name)")
			let editor = workspace.pane(.main).editor
			let style = editor.style(at: try offset(of: sample.probe, in: editor))
			#expect(style != 0, "\(sample.name) \(appearance): \(sample.probe) has the default style")
			let defaultFore = editor.send(Sci.SCI_STYLEGETFORE, wParam: Sci.STYLE_DEFAULT)
			#expect(
				editor.send(Sci.SCI_STYLEGETFORE, wParam: style) != defaultFore,
				"\(sample.name) \(appearance): style \(style) has the default colour")
		}
	}

	/// Exact file names and the first line decide while the extension says plain text (LANG-NAME-1,
	/// LANG-HEAD-1).
	@Test func fileNamesAndFirstLinesDecideThroughTheWorkspace() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let makefile = try await open("all:\n\techo done\n", as: "Makefile", in: directory, workspace: workspace)
		#expect(makefile.languageName == "makefile")
		let script = try await open(
			"#!/usr/bin/env python3\ndef f():\n    pass\n", as: "runme", in: directory, workspace: workspace)
		#expect(script.languageName == "python")
		let editor = workspace.pane(.main).editor
		#expect(editor.style(at: try offset(of: "def", in: editor)) == Sci.SCE_P_WORD)
		let feed = try await open(
			"<?xml version=\"1.0\"?>\n<feed/>\n", as: "feed", in: directory, workspace: workspace)
		#expect(feed.languageName == "xml")
		#expect(workspace.store.languageStyles.shortName(forLanguage: feed.languageName) == "XML")
	}

	// MARK: - Save As

	/// Save As to a `.cpp` name gives the buffer the cpp language and relexes it in place
	/// (Buffer::setFileName, Buffer.cpp:311-362).
	@Test func saveAsToACppNameRelexes() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try #require(workspace.activeBuffer)
		let editor = workspace.pane(.main).editor
		try editor.setText(Data("return 0;\n".utf8))
		#expect(buffer.languageName == "normal")
		try buffer.save(to: directory.appendingPathComponent("x.cpp"), binding: try .destination(directory.appendingPathComponent("x.cpp")))
		#expect(buffer.languageName == "cpp")
		#expect(editor.style(at: 0) == Sci.SCE_C_WORD)
	}

	/// A save whose name says plain text asks the saved text (Buffer.cpp:1712-1724).
	@Test func savingPlainTextThatStartsLikeXMLMakesItXML() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try #require(workspace.activeBuffer)
		try workspace.pane(.main).editor.setText(Data("<?xml version=\"1.0\"?>\n<a/>\n".utf8))
		try buffer.save(to: directory.appendingPathComponent("notes"), binding: try .destination(directory.appendingPathComponent("notes")))
		#expect(buffer.languageName == "xml")
	}

	// MARK: - The content window (LANG-HEAD-1)

	/// Upstream's first load block: `blockSize` is 128 KiB + 4 (Buffer.cpp:56), the first `fread`
	/// fills it (:2239) and the detector gets exactly that block (:2278).
	private static let firstBlock = 128 * 1024 + 4

	private static func xmlAfter(spaces count: Int) -> String {
		String(repeating: " ", count: count) + "<?xml version=\"1.0\"?>\n<a/>\n"
	}

	/// The detector skips leading whitespace across the whole first block, not a short prefix.
	@Test(arguments: [1_020, 2_000])
	func leadingWhitespaceInsideTheFirstBlockIsSkipped(spaces: Int) async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try await open(Self.xmlAfter(spaces: spaces), as: "feed", in: directory, workspace: workspace)
		#expect(buffer.languageName == "xml", "\(spaces) spaces")
	}

	/// The bound is upstream's block: `<?xml` ending on the block's last byte is still XML; starting
	/// on the byte after the block, the detector sees only whitespace and answers plain text.
	@Test func aSignatureAfterTheFirstBlockIsNotSeen() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let atTheEdge = try await open(
			Self.xmlAfter(spaces: Self.firstBlock - 5), as: "edge", in: directory, workspace: workspace)
		#expect(atTheEdge.languageName == "xml")
		let past = try await open(
			Self.xmlAfter(spaces: Self.firstBlock), as: "past", in: directory, workspace: workspace)
		#expect(past.languageName == "normal")
	}

	/// On save the detector gets the whole saved document (Buffer.cpp:1583-1584, 1718), so even a
	/// signature past the load block is seen.
	@Test func saveDetectsFromTheWholeDocument() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try #require(workspace.activeBuffer)
		try workspace.pane(.main).editor.setText(Data(Self.xmlAfter(spaces: Self.firstBlock + 10).utf8))
		try buffer.save(to: directory.appendingPathComponent("notes"), binding: try .destination(directory.appendingPathComponent("notes")))
		#expect(buffer.languageName == "xml")
	}

	// MARK: - session.xml (LANG-USER-1)

	/// A language restored from a session is kept: neither the file's name on open nor a Save As to
	/// another extension replaces it, and the view is coloured for it.
	@Test func aRestoredLanguageIsKeptWhateverTheName() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try await open("def f():\n    pass\n", as: "notes.txt", in: directory, workspace: workspace)
		#expect(buffer.languageName == "normal")
		buffer.setLanguageName(workspace.store.languageStyles.language(forSessionName: "Python"))
		#expect(buffer.languageName == "python")
		let editor = workspace.pane(.main).editor
		#expect(editor.style(at: 0) == Sci.SCE_P_WORD)

		try buffer.save(to: directory.appendingPathComponent("renamed.cpp"), binding: try .destination(directory.appendingPathComponent("renamed.cpp")))
		#expect(buffer.languageName == "python")
		#expect(editor.style(at: 0) == Sci.SCE_P_WORD)
	}

	/// A large file keeps the `null` lexer even when a session names a language for it (Buffer.cpp:350-354).
	@Test func aLargeFileStaysUnstyledWhateverItsLanguage() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let buffer = try await open("return 0;\n", as: "big.txt", in: directory, workspace: workspace)
		buffer.markLargeFileForTesting()
		buffer.setLanguageName("cpp")
		#expect(workspace.pane(.main).editor.style(at: 0) == 0)
	}

	// MARK: - Appearance (STYLE-APPEAR-1)

	/// Changing the appearance sets every shown view up again from the other styles file.
	@Test func anAppearanceChangeReappliesEveryView() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		_ = try await open("def f():\n    pass\n", as: "a.py", in: directory, workspace: workspace)
		await workspace.cloneActiveToOtherView()
		let styles = workspace.store.languageStyles
		let light = Self.colorRef(styles.defaultBackgroundRGB(for: .light))
		let dark = Self.colorRef(styles.defaultBackgroundRGB(for: .dark))
		#expect(light != dark)
		for view in EditorViewID.allCases {
			#expect(workspace.pane(view).editor.send(Sci.SCI_STYLEGETBACK, wParam: Sci.STYLE_DEFAULT) == light)
		}
		// Colours belong to the view: the clone's view has the keyword colour too.
		let keyword = { (view: EditorViewID) in
			workspace.pane(view).editor.send(Sci.SCI_STYLEGETFORE, wParam: Sci.SCE_P_WORD)
		}
		#expect(keyword(.sub) == keyword(.main))
		#expect(keyword(.sub) != workspace.pane(.sub).editor.send(Sci.SCI_STYLEGETFORE, wParam: Sci.STYLE_DEFAULT))
		workspace.appearance = .dark
		for view in EditorViewID.allCases {
			let editor = workspace.pane(view).editor
			#expect(editor.send(Sci.SCI_STYLEGETBACK, wParam: Sci.STYLE_DEFAULT) == dark, "\(view)")
			// The keyword keeps its style number and takes the dark file's colour.
			#expect(editor.style(at: 0) == Sci.SCE_P_WORD, "\(view)")
		}
		workspace.appearance = .light
		#expect(workspace.pane(.main).editor.send(Sci.SCI_STYLEGETBACK, wParam: Sci.STYLE_DEFAULT) == light)
	}

	// MARK: - Missing files

	/// Without the model files the workspace still opens, and a file opens as plain text.
	@Test func missingModelFilesLeavePlainText() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let empty = directory.appendingPathComponent("no-models", isDirectory: true)
		try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: true)
		let workspace = try #require(Workspace(modelsDirectory: empty))
		let buffer = try await open("def f():\n    pass\n", as: "a.py", in: directory, workspace: workspace)
		#expect(buffer.languageName == "normal")
		#expect(workspace.pane(.main).editor.style(at: 0) == 0)
		#expect(workspace.store.languageStyles.shortName(forLanguage: buffer.languageName) == "Normal text")
		#expect(workspace.store.languageStyles.defaultBackgroundRGB(for: .dark) == 0xFFFFFF)
	}

	/// The lexer the view's document carries (SCI_GETLEXERLANGUAGE).
	private func lexerName(_ editor: Editor) -> String {
		let length = editor.send(Sci.SCI_GETLEXERLANGUAGE)
		var bytes = [CChar](repeating: 0, count: length + 1)
		bytes.withUnsafeMutableBufferPointer { pointer in
			_ = editor.send(Sci.SCI_GETLEXERLANGUAGE, lParam: Int(bitPattern: pointer.baseAddress))
		}
		return String(decoding: bytes.prefix(length).map { UInt8(bitPattern: $0) }, as: UTF8.self)
	}

	/// How a models directory can fail: one of the three files missing, or one not well-formed.
	enum ModelFailure: String, CaseIterable, Sendable {
		case noLanguages, noLightStyles, noDarkStyles, malformedLanguages, malformedLightStyles
	}

	private func modelsDirectory(_ failure: ModelFailure, in directory: URL) throws -> URL {
		let models = directory.appendingPathComponent("models-\(failure.rawValue)", isDirectory: true)
		try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
		for name in [
			LanguageStyles.languagesFileName, LanguageStyles.lightStylesFileName, LanguageStyles.darkStylesFileName,
		] {
			try FileManager.default.copyItem(
				at: TestSupport.modelsDirectory.appendingPathComponent(name),
				to: models.appendingPathComponent(name))
		}
		func file(_ name: String) -> URL { models.appendingPathComponent(name) }
		switch failure {
		case .noLanguages: try FileManager.default.removeItem(at: file(LanguageStyles.languagesFileName))
		case .noLightStyles: try FileManager.default.removeItem(at: file(LanguageStyles.lightStylesFileName))
		case .noDarkStyles: try FileManager.default.removeItem(at: file(LanguageStyles.darkStylesFileName))
		case .malformedLanguages:
			try Data("<NotepadPlus><Languages>".utf8).write(to: file(LanguageStyles.languagesFileName))
		case .malformedLightStyles:
			try Data("<NotepadPlus><LexerStyles>".utf8).write(to: file(LanguageStyles.lightStylesFileName))
		}
		return models
	}

	/// With any model file missing or malformed, no rule picks a language: exact names, shebangs,
	/// extensions and first lines all open as plain text with the `null` lexer, in both appearances,
	/// and a session's language reads as plain text too (langs.md and stylers.md, "Edge cases").
	/// The one logged error is not observable here; the directory is read once, so it is logged once.
	@Test(arguments: ModelFailure.allCases)
	func aFailedModelLoadForcesPlainText(failure: ModelFailure) async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let models = try modelsDirectory(failure, in: directory)
		let workspace = try #require(Workspace(modelsDirectory: models))
		let styles = workspace.store.languageStyles
		#expect(LanguageStyles.load(from: models) === styles)
		#expect(styles.language(forSessionName: "Python") == "normal")
		let files = [
			("Makefile", "all:\n\techo done\n"), ("runme", "#!/usr/bin/env python3\nprint(1)\n"),
			("x.py", "def f():\n    pass\n"), ("feed", "<?xml version=\"1.0\"?>\n<a/>\n"),
		]
		for appearance in [Appearance.light, .dark] {
			workspace.appearance = appearance
			for (name, text) in files {
				let url = try TestSupport.write(text, to: "\(appearance)-\(name)", in: directory)
				let renamed = url.deletingLastPathComponent()
					.appendingPathComponent("\(appearance)", isDirectory: true)
				try FileManager.default.createDirectory(at: renamed, withIntermediateDirectories: true)
				let target = renamed.appendingPathComponent(name)
				try FileManager.default.moveItem(at: url, to: target)
				let buffer = try #require(await workspace.open(url: target))
				#expect(buffer.languageName == "normal", "\(failure) \(appearance) \(name)")
				#expect(lexerName(workspace.pane(.main).editor) == "null", "\(failure) \(appearance) \(name)")
			}
		}
	}

	// MARK: - Line-number margin and inset (ui-chrome slice 2d)

	/// Lays the pane's view out at a fixed size and paints it, which is what sizes the margin
	/// (SCN_PAINTED, NppNotification.cpp:566-589).
	private func paint(_ editor: Editor) {
		editor.view.frame = NSRect(x: 0, y: 0, width: 600, height: 400)
		editor.view.layoutSubtreeIfNeeded()
		let bitmap = editor.view.bitmapImageRepForCachingDisplay(in: editor.view.bounds)!
		editor.view.cacheDisplay(in: editor.view.bounds, to: bitmap)
	}

	private func digitWidth(_ editor: Editor) -> Int {
		"8".withCString { pointer in
			editor.send(Sci.SCI_TEXTWIDTH, wParam: Sci.STYLE_LINENUMBER, lParam: Int(bitPattern: pointer))
		}
	}

	/// The margin is 8 px plus one "8" per digit of the last visible line, at least three
	/// (updateLineNumberWidth, ScintillaEditView.cpp:3581-3611); scrolling to the end of a
	/// 12,000-line document widens it to five.
	@Test func theMarginFollowsTheLastVisibleLine() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		let editor = workspace.pane(.main).editor

		let short = (1...5).map { "int v\($0) = \($0);" }.joined(separator: "\n") + "\n"
		_ = try await open(short, as: "five.cpp", in: directory, workspace: workspace)
		paint(editor)
		let eight = digitWidth(editor)
		#expect(eight > 0)
		#expect(editor.send(Sci.SCI_GETMARGINWIDTHN, wParam: 0) == 8 + 3 * eight)

		let long = (1...12_000).map { "int v\($0) = \($0);" }.joined(separator: "\n") + "\n"
		_ = try await open(long, as: "long.cpp", in: directory, workspace: workspace)
		paint(editor)
		#expect(editor.send(Sci.SCI_GETMARGINWIDTHN, wParam: 0) == 8 + 3 * eight)
		editor.send(Sci.SCI_DOCUMENTEND)
		paint(editor)
		#expect(editor.send(Sci.SCI_GETMARGINWIDTHN, wParam: 0) == 8 + 5 * eight)
	}

	/// Text starts 6 px from the margin, and setting up a language keeps it.
	@Test func theTextInsetSurvivesALanguage() async throws {
		let directory = try TestSupport.temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let workspace = try TestSupport.workspace()
		_ = try await open("def f():\n    pass\n", as: "a.py", in: directory, workspace: workspace)
		let editor = workspace.pane(.main).editor
		#expect(editor.send(Sci.SCI_GETMARGINLEFT) == EditorPane.textInset)
		#expect(EditorPane.textInset == 6)
		workspace.appearance = .dark
		#expect(editor.send(Sci.SCI_GETMARGINLEFT) == 6)
	}
}
