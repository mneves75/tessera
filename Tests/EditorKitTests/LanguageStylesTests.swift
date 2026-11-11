import AppKit
import Foundation
import NppCore
import NppEngine
import Testing

@testable import EditorKit

// The engine view already answers both methods with these exact selectors; T2 moves this conformance
// into EditorKit (docs/specs/m4a/tickets.md, T1 item 4).
extension NPEEditorView: @retroactive NPCScintillaMessaging {}

/// The fixtures of docs/spec/02-formats/langs.md (LANG-01…05) and stylers.md (STYLE-01…05), run
/// against Notepad++'s extracted readers, language choice and lexer setup (ADR 0009).
@MainActor
struct LanguageStylesTests {
	init() {
		// Scintilla's Cocoa view asks AppKit for cursors while it initialises (EngineTests.swift).
		_ = NSApplication.shared
	}

	// MARK: - Inputs

	private static let modelsDirectory = URL(fileURLWithPath: #filePath)
		.deletingLastPathComponent()  // EditorKitTests
		.deletingLastPathComponent()  // Tests
		.deletingLastPathComponent()  // repository root
		.appendingPathComponent("Sources/NppCore/upstream/models", isDirectory: true)

	private static func model(_ name: String) throws -> Data {
		try Data(contentsOf: modelsDirectory.appendingPathComponent(name))
	}

	private static func lightStyles(fontInstalled: ((String) -> Bool)? = nil) throws -> NPCLanguageStyles {
		try NPCLanguageStyles(
			languagesData: model("langs.model.xml"), stylesData: model("stylers.model.xml"),
			fontInstalled: fontInstalled)
	}

	private static func darkStyles() throws -> NPCLanguageStyles {
		try NPCLanguageStyles(
			languagesData: model("langs.model.xml"), stylesData: model("DarkModeDefault.xml"),
			fontInstalled: nil)
	}

	private static func xml(_ text: String) -> Data { Data(text.utf8) }

	/// A styles file with only a Default Style, for the fixtures that build their own languages file.
	private static let minimalStyles = xml("""
		<NotepadPlus><LexerStyles/><GlobalStyles>
		<WidgetStyle name="Default Style" styleID="32" fgColor="000000" bgColor="FFFFFF" fontName="Menlo" fontStyle="0" fontSize="10"/>
		</GlobalStyles></NotepadPlus>
		""")

	private func makeView() throws -> NPEEditorView {
		let editor = try #require(Editor())
		return try #require(editor.view as? NPEEditorView)
	}

	/// COLORREF (0x00BBGGRR) of 0xRRGGBB.
	private static func colorRef(_ rgb: Int) -> Int {
		((rgb >> 16) & 0xFF) | (rgb & 0xFF00) | ((rgb & 0xFF) << 16)
	}

	// MARK: - Independent reading of the model files (Foundation's XML parser, not the extract)

	private struct FileStyle {
		var styleID: Int
		var fg: Int?
		var bg: Int?
		var colorStyle: Int
		var fontStyle: Int?
		var keywordClass: String?
		var words: String
	}

	private static func document(_ data: Data) throws -> XMLDocument {
		try XMLDocument(data: data, options: [])
	}

	private static func hex(_ string: String?) -> Int? {
		guard let string, string.count == 6 else { return nil }
		return Int(string, radix: 16)
	}

	/// The `<WordsStyle>` entries of one `<LexerType>`, in file order.
	private static func wordsStyles(lexer: String, in data: Data) throws -> [FileStyle] {
		let nodes = try document(data).nodes(
			forXPath: "/NotepadPlus/LexerStyles/LexerType[@name='\(lexer)']/WordsStyle")
		return nodes.compactMap { node in
			guard let element = node as? XMLElement,
				let id = element.attribute(forName: "styleID")?.stringValue.flatMap({ Int($0) })
			else { return nil }
			return FileStyle(
				styleID: id,
				fg: hex(element.attribute(forName: "fgColor")?.stringValue),
				bg: hex(element.attribute(forName: "bgColor")?.stringValue),
				colorStyle: element.attribute(forName: "colorStyle")?.stringValue.flatMap { Int($0) } ?? 3,
				fontStyle: element.attribute(forName: "fontStyle")?.stringValue.flatMap { Int($0) },
				keywordClass: element.attribute(forName: "keywordClass")?.stringValue,
				words: element.stringValue ?? "")
		}
	}

	/// The text of `<Keywords name="…">` for one `<Language>`, keyed by the list name.
	private static func languageKeywords(language: String, in data: Data) throws -> [String: String] {
		let nodes = try document(data).nodes(
			forXPath: "/NotepadPlus/Languages/Language[@name='\(language)']/Keywords")
		var result: [String: String] = [:]
		for node in nodes {
			guard let element = node as? XMLElement,
				let name = element.attribute(forName: "name")?.stringValue
			else { continue }
			result[name] = element.stringValue ?? ""
		}
		return result
	}

	// MARK: - Readers

	@Test func readsTheThreeModelFilesWithUpstreamCounts() throws {
		let light = try Self.lightStyles()
		#expect(light.languageNames.count == 96)
		#expect(light.languageNames.first == "normal")
		#expect(light.languageNames.contains("python"))

		// The 93 lexer types and 53 widget styles both files carry (stylers.md "Schema").
		for file in ["stylers.model.xml", "DarkModeDefault.xml"] {
			let document = try Self.document(Self.model(file))
			#expect(try document.nodes(forXPath: "/NotepadPlus/LexerStyles/LexerType").count == 93)
			#expect(try document.nodes(forXPath: "/NotepadPlus/GlobalStyles/WidgetStyle").count == 53)
		}

		// The Default Style as the light model writes it.
		#expect(light.defaultForegroundRGB == 0x000000)
		#expect(light.defaultBackgroundRGB == 0xFFFFFF)
		#expect(light.defaultFontName == "Courier New")
		#expect(light.defaultFontSize == 10)

		// The dark theme's Default Style, read independently.
		let dark = try Self.darkStyles()
		let darkDefault = try #require(
			try Self.document(Self.model("DarkModeDefault.xml"))
				.nodes(forXPath: "/NotepadPlus/GlobalStyles/WidgetStyle[@styleID='32']").first as? XMLElement)
		#expect(dark.defaultForegroundRGB == Self.hex(darkDefault.attribute(forName: "fgColor")?.stringValue))
		#expect(dark.defaultBackgroundRGB == Self.hex(darkDefault.attribute(forName: "bgColor")?.stringValue))
	}

	@Test func malformedXMLIsAnError() throws {
		#expect(throws: (any Error).self) {
			_ = try NPCLanguageStyles(
				languagesData: Self.xml("<NotepadPlus><Languages>"), stylesData: Self.minimalStyles,
				fontInstalled: nil)
		}
		#expect(throws: (any Error).self) {
			_ = try NPCLanguageStyles(
				languagesData: Self.xml("<NotepadPlus/>"), stylesData: Data(), fontInstalled: nil)
		}
		// Well-formed but not a languages file: no languages, every file is plain text (langs.md).
		let empty = try NPCLanguageStyles(
			languagesData: Self.xml("<Other/>"), stylesData: Self.minimalStyles, fontInstalled: nil)
		#expect(empty.languageNames.isEmpty)
		#expect(empty.languageName(forFileName: "a.py", firstBytes: nil) == "normal")
	}

	// MARK: - LANG-01

	/// LANG-01: every `<Language>` in langs.model.xml resolves to a lexer the engine can create.
	@Test func lang01EveryModelLanguageResolvesToALexerTheEngineHas() throws {
		let styles = try Self.lightStyles()
		let engineLexers = Set(NPEEditorView.lexerNames)
		let view = try makeView()
		for name in styles.languageNames {
			let lexer = try #require(styles.lexerName(forLanguage: name), "\(name) is not in the table")
			#expect(engineLexers.contains(lexer), "\(name) uses \(lexer), which Lexilla lacks")
			#expect(throws: Never.self, "\(name)") { try styles.apply(language: name, to: view) }
		}
	}

	// MARK: - LANG-02

	/// LANG-02: extension lookup — a lexer's own extension list first, then the languages from last
	/// to first, case-insensitive, and a 64-character word ends the search (Common.cpp:324-359).
	@Test func lang02ExtensionLookup() throws {
		let word63 = String(repeating: "a", count: 63)
		let word64 = String(repeating: "b", count: 64)
		let languages = Self.xml("""
			<NotepadPlus><Languages>
			<Language name="normal" ext="txt"/>
			<Language name="c" ext="dup cc"/>
			<Language name="cpp" ext="dup"/>
			<Language name="python" ext="\(word63) py"/>
			<Language name="ruby" ext="\(word64) rb"/>
			<Language name="perl" ext="lex"/>
			</Languages></NotepadPlus>
			""")
		let styles = try NPCLanguageStyles(
			languagesData: languages,
			stylesData: Self.xml("""
				<NotepadPlus><LexerStyles><LexerType name="bash" desc="Shell" ext="lex"/></LexerStyles>
				<GlobalStyles/></NotepadPlus>
				"""),
			fontInstalled: nil)

		#expect(styles.languageName(forFileName: "x.cc", firstBytes: nil) == "c")
		// A duplicated extension goes to the later language.
		#expect(styles.languageName(forFileName: "x.dup", firstBytes: nil) == "cpp")
		// Case is ignored.
		#expect(styles.languageName(forFileName: "X.DUP", firstBytes: nil) == "cpp")
		#expect(styles.languageName(forFileName: "/some/dir/X.Py", firstBytes: nil) == "python")
		// A 63-character word matches; a 64-character word stops the search, so the word after it
		// is never reached.
		#expect(styles.languageName(forFileName: "x.\(word63)", firstBytes: nil) == "python")
		#expect(styles.languageName(forFileName: "x.\(word64)", firstBytes: nil) == "normal")
		#expect(styles.languageName(forFileName: "x.rb", firstBytes: nil) == "normal")
		// The lexer's own list (stylers.xml `ext`) wins over the languages' lists.
		#expect(styles.languageName(forFileName: "x.lex", firstBytes: nil) == "bash")
		// No extension, an unknown one, and a dot before a separator.
		#expect(styles.languageName(forFileName: "x", firstBytes: nil) == "normal")
		#expect(styles.languageName(forFileName: "x.unknown", firstBytes: nil) == "normal")
		#expect(styles.languageName(forFileName: "dir.py/file", firstBytes: nil) == "normal")

		// The pristine model: `h` is in both c and cpp, and cpp comes later.
		let model = try Self.lightStyles()
		#expect(model.languageName(forFileName: "main.cpp", firstBytes: nil) == "cpp")
		#expect(model.languageName(forFileName: "a.h", firstBytes: nil) == "cpp")
		#expect(model.languageName(forFileName: "a.py", firstBytes: nil) == "python")
		#expect(model.languageName(forFileName: "a.json", firstBytes: nil) == "json")
		#expect(model.languageName(forFileName: "a.sh", firstBytes: nil) == "bash")
		#expect(model.languageName(forFileName: "a.sql", firstBytes: nil) == "sql")
		#expect(model.languageName(forFileName: "a.xml", firstBytes: nil) == "xml")
	}

	// MARK: - LANG-03

	/// LANG-03: the exact-name table of Buffer::setFileName (Buffer.cpp:332-343), in mixed case.
	@Test func lang03ExactFileNamesInMixedCase() throws {
		let styles = try Self.lightStyles()
		let cases: [(String, String)] = [
			("MAKEFILE", "makefile"), ("/src/project/Makefile", "makefile"), ("gnuMakefile", "makefile"),
			("cmakelists.TXT", "cmake"), ("SCONSTRUCT", "python"), ("sconscript", "python"),
			("WScript", "python"), ("rakefile", "ruby"), ("VAGRANTFILE", "ruby"),
			("Crontab", "bash"), ("pkgbuild", "bash"), ("ApkBuild", "bash"),
		]
		for (fileName, expected) in cases {
			#expect(styles.languageName(forFileName: fileName, firstBytes: nil) == expected, "\(fileName)")
		}
		// Only the exact name: a suffix or prefix is plain text.
		#expect(styles.languageName(forFileName: "Makefile.bak", firstBytes: nil) == "normal")
		#expect(styles.languageName(forFileName: "myMakefile", firstBytes: nil) == "normal")
	}

	// MARK: - LANG-04

	/// LANG-04: each first-line pattern decides at position 0 of the examined text and not at
	/// position 1 (Buffer.cpp:1947-2039). Leading whitespace and a BOM are skipped first.
	@Test func lang04FirstLinePatterns() throws {
		let styles = try Self.lightStyles()
		func language(_ text: String, file: String = "noextension") -> String {
			styles.languageName(forFileName: file, firstBytes: Data(text.utf8))
		}
		let patterns: [(String, String)] = [
			("<?xml version=\"1.0\"?>", "xml"), ("<?php echo 1;", "php"), ("<html>", "html"),
			("<!DOCTYPE html>", "html"), ("<? echo", "php"),
		]
		for (text, expected) in patterns {
			#expect(language(text) == expected, "\(text) at 0")
			#expect(language("x" + text) == "normal", "\(text) at 1")
		}
		// Whitespace and a UTF-8 BOM before the pattern are skipped, so the pattern is still at 0.
		#expect(language(" \t\r\n<?xml version=\"1.0\"?>") == "xml")
		#expect(styles.languageName(
			forFileName: "noextension",
			firstBytes: Data([0xEF, 0xBB, 0xBF]) + Data("<html>".utf8)) == "html")
		// Shebangs.
		#expect(language("#!/bin/sh\necho") == "bash")
		#expect(language("#!/usr/bin/env python3\n") == "python")
		#expect(language("#!/usr/bin/perl -w") == "perl")
		#expect(language("#!/usr/bin/env node") == "javascript.js")
		#expect(language("#!/usr/bin/awk -f") == "normal")
		// Three bytes or fewer are never examined.
		#expect(language("<?x") == "normal")
		// The name decides first: a known extension is never overruled by the content.
		#expect(language("<?xml version=\"1.0\"?>", file: "a.py") == "python")
		#expect(language("<?xml version=\"1.0\"?>", file: "a.txt") == "xml")
	}

	// MARK: - LANG-05

	/// LANG-05: `tabSettings` 132 (four, spaces), −1 (the preference: four, tabs) and 128 (size bits
	/// 0: ignored) — Parameters.h:997-1005 and setTabSettings (ScintillaEditView.cpp:4436-4451).
	@Test func lang05TabSettings() throws {
		let languages = Self.xml("""
			<NotepadPlus><Languages>
			<Language name="python" ext="py" tabSettings="132" backspaceUnindent="yes"/>
			<Language name="ruby" ext="rb"/>
			<Language name="perl" ext="pl" tabSettings="128"/>
			<Language name="lua" ext="lua" tabSettings="10"/>
			</Languages></NotepadPlus>
			""")
		let styles = try NPCLanguageStyles(
			languagesData: languages, stylesData: Self.minimalStyles, fontInstalled: nil)
		let view = try makeView()
		func tabs(_ language: String) throws -> (width: Int, useTabs: Int, unindent: Int) {
			// Start from values no rule produces, so every answer is the apply's.
			_ = view.message(UInt32(Sci.SCI_SETTABWIDTH), wParam: 7, lParam: 0)
			_ = view.message(UInt32(Sci.SCI_SETUSETABS), wParam: 0, lParam: 0)
			_ = view.message(UInt32(Sci.SCI_SETBACKSPACEUNINDENTS), wParam: 0, lParam: 0)
			try styles.apply(language: language, to: view)
			return (
				view.message(UInt32(Sci.SCI_GETTABWIDTH), wParam: 0, lParam: 0),
				view.message(UInt32(Sci.SCI_GETUSETABS), wParam: 0, lParam: 0),
				view.message(UInt32(Sci.SCI_GETBACKSPACEUNINDENTS), wParam: 0, lParam: 0))
		}
		let python = try tabs("python")
		#expect(python.width == 4 && python.useTabs == 0 && python.unindent == 1)
		let ruby = try tabs("ruby")
		#expect(ruby.width == 4 && ruby.useTabs == 1 && ruby.unindent == 0)
		let perl = try tabs("perl")
		#expect(perl.width == 4 && perl.useTabs == 1 && perl.unindent == 0)
		let lua = try tabs("lua")
		#expect(lua.width == 10 && lua.useTabs == 1)

		// The model sets 132 for python and yaml only.
		let model = try Self.lightStyles()
		_ = view.message(UInt32(Sci.SCI_SETUSETABS), wParam: 1, lParam: 0)
		try model.apply(language: "yaml", to: view)
		#expect(view.message(UInt32(Sci.SCI_GETUSETABS), wParam: 0, lParam: 0) == 0)
		try model.apply(language: "cpp", to: view)
		#expect(view.message(UInt32(Sci.SCI_GETUSETABS), wParam: 0, lParam: 0) == 1)
	}

	// MARK: - STYLE-01

	/// STYLE-01: every style of the cpp, python, xml, json, bash and sql lexers reads back from the
	/// view as the file says, in both appearances. (markdown has no lexer type in Notepad++ v8.9.9:
	/// it ships as a user-defined language, which is M4.)
	@Test(arguments: ["cpp", "python", "xml", "json", "bash", "sql"])
	func style01StylesReadBackAsTheFileSays(language: String) throws {
		for (file, styles) in [
			("stylers.model.xml", try Self.lightStyles()), ("DarkModeDefault.xml", try Self.darkStyles()),
		] {
			let fileStyles = try Self.wordsStyles(lexer: language, in: Self.model(file))
			#expect(!fileStyles.isEmpty, "\(file) has no \(language) lexer type")
			let view = try makeView()
			try styles.apply(language: language, to: view)

			// The last entry for a style number is the one applied last.
			var lastByID: [Int: FileStyle] = [:]
			for style in fileStyles { lastByID[style.styleID] = style }
			for (id, style) in lastByID.sorted(by: { $0.key < $1.key }) {
				// 32-39 are Scintilla's predefined styles, which the global styles set after the lexer.
				if (32...39).contains(id) { continue }
				let label = "\(file) \(language) style \(id)"
				if let fg = style.fg, style.colorStyle & 1 != 0 {
					#expect(
						view.message(UInt32(Sci.SCI_STYLEGETFORE), wParam: UInt(id), lParam: 0)
							== Self.colorRef(fg), "\(label) fore")
				}
				if let bg = style.bg, style.colorStyle & 2 != 0 {
					#expect(
						view.message(UInt32(Sci.SCI_STYLEGETBACK), wParam: UInt(id), lParam: 0)
							== Self.colorRef(bg), "\(label) back")
				}
				if let fontStyle = style.fontStyle, fontStyle != -1 {
					#expect(
						(view.message(UInt32(Sci.SCI_STYLEGETBOLD), wParam: UInt(id), lParam: 0) != 0)
							== (fontStyle & 1 != 0), "\(label) bold")
					#expect(
						(view.message(UInt32(Sci.SCI_STYLEGETITALIC), wParam: UInt(id), lParam: 0) != 0)
							== (fontStyle & 2 != 0), "\(label) italic")
				}
			}
		}
	}

	// MARK: - STYLE-02

	/// A view that records what the extract sends and forwards it to a real view, because the
	/// substyle ids SCI_ALLOCATESUBSTYLES answers feed the calls after it (ADR 0009).
	@MainActor
	final class RecordingView: NSObject, NPCScintillaMessaging {
		let target: NPEEditorView
		var keywordSets: [Int: [String]] = [:]
		var identifiers: [Int: String] = [:]
		var fonts: [Int: String] = [:]
		var sizes: [Int: Int] = [:]
		var lexers: [String] = []

		init(target: NPEEditorView) {
			self.target = target
		}

		private static func string(_ pointer: Int) -> String {
			guard let raw = UnsafePointer<CChar>(bitPattern: pointer) else { return "" }
			return String(cString: raw)
		}

		func message(_ message: UInt32, wParam: UInt, lParam: Int) -> Int {
			switch Int(message) {
			case Sci.SCI_SETKEYWORDS:
				keywordSets[Int(wParam), default: []].append(Self.string(lParam))
			case Sci.SCI_SETIDENTIFIERS:
				identifiers[Int(wParam)] = Self.string(lParam)
			case Sci.SCI_STYLESETFONT:
				fonts[Int(wParam)] = Self.string(lParam)
			case Sci.SCI_STYLESETSIZE:
				sizes[Int(wParam)] = lParam
			default:
				break
			}
			return target.message(message, wParam: wParam, lParam: lParam)
		}

		func setLexerNamed(_ name: String) throws {
			lexers.append(name)
			try target.setLexerNamed(name)
		}
	}

	/// STYLE-02: the keyword sets a C++ view receives, set by set (setCppLexer,
	/// ScintillaEditView.cpp:1242-1287): set 0 is instre1, set 1 type1, set 2 the doxygen words
	/// (cpp's type2, sent as they are), set 3 instre2; each concatenated set is the style's own words,
	/// a space, then the language's (STYLE-LEX-4). The substyles take substyle1…8 (STYLE-LEX-5).
	@Test func style02CppKeywordSetsSetBySet() throws {
		let langs = try Self.model("langs.model.xml")
		let stylers = try Self.model("stylers.model.xml")
		let languageWords = try Self.languageKeywords(language: "cpp", in: langs)
		var styleWords: [String: String] = [:]
		for style in try Self.wordsStyles(lexer: "cpp", in: stylers) {
			if let keywordClass = style.keywordClass, !style.words.isEmpty {
				styleWords[keywordClass] = style.words
			}
		}
		func concatenated(_ list: String) -> String {
			(styleWords[list] ?? "") + " " + (languageWords[list] ?? "")
		}

		let recorder = RecordingView(target: try makeView())
		try Self.lightStyles().apply(language: "cpp", to: recorder)

		#expect(recorder.lexers == ["cpp"])
		#expect(Set(recorder.keywordSets.keys) == [0, 1, 2, 3])
		#expect(recorder.keywordSets[0] == [concatenated("instre1")])
		#expect(recorder.keywordSets[1] == [concatenated("type1")])
		#expect(recorder.keywordSets[2] == [languageWords["type2"] ?? ""])
		#expect(recorder.keywordSets[3] == [concatenated("instre2")])
		#expect(!(languageWords["instre1"] ?? "").isEmpty)

		// Eight substyles of SCE_C_IDENTIFIER, in order, from the first id the engine allocated.
		#expect(recorder.identifiers.count == 8)
		let first = try #require(recorder.identifiers.keys.min())
		for index in 0..<8 {
			#expect(recorder.identifiers[first + index] == concatenated("substyle\(index + 1)"), "substyle\(index + 1)")
		}
	}

	// MARK: - STYLE-03

	/// STYLE-03: a styles file without the language's `<LexerType>`: the lexer is still created and
	/// its keyword sets sent, and every style keeps the Default Style (makeStyle, :1587-1603).
	@Test func style03NoLexerTypeKeepsTheDefaultStyle() throws {
		let styles = try NPCLanguageStyles(
			languagesData: Self.model("langs.model.xml"),
			stylesData: Self.xml("""
				<NotepadPlus><LexerStyles><LexerType name="cpp" desc="C++" ext="">
				<WordsStyle name="DEFAULT" styleID="11" fgColor="FF0000" bgColor="00FF00"/>
				</LexerType></LexerStyles><GlobalStyles>
				<WidgetStyle name="Default Style" styleID="32" fgColor="112233" bgColor="445566" fontName="Menlo" fontStyle="0" fontSize="10"/>
				</GlobalStyles></NotepadPlus>
				"""),
			fontInstalled: nil)
		let recorder = RecordingView(target: try makeView())
		try styles.apply(language: "python", to: recorder)
		#expect(recorder.lexers == ["python"])
		for id in [0, 1, 5, 11, 20] {
			#expect(recorder.target.message(UInt32(Sci.SCI_STYLEGETFORE), wParam: UInt(id), lParam: 0) == Self.colorRef(0x112233))
			#expect(recorder.target.message(UInt32(Sci.SCI_STYLEGETBACK), wParam: UInt(id), lParam: 0) == Self.colorRef(0x445566))
		}
		// No style supplies words, so set 0 is a space and python's own instre1.
		let pythonWords = try Self.languageKeywords(language: "python", in: Self.model("langs.model.xml"))
		#expect(recorder.keywordSets[0] == [" " + (pythonWords["instre1"] ?? "")])
	}

	// MARK: - STYLE-04

	/// STYLE-04: Courier New and a face the host does not have become Menlo, an installed face is sent
	/// as written, and sizes are scaled by 96/72 and rounded (STYLE-FONT-1, STYLE-FONT-2).
	@Test func style04FontMappingAndSizeScaling() throws {
		let stylers = Self.xml("""
			<NotepadPlus><LexerStyles><LexerType name="python" desc="Python" ext="">
			<WordsStyle name="A" styleID="1" fgColor="000000" bgColor="FFFFFF" fontName="Fira Code" fontSize="9"/>
			<WordsStyle name="B" styleID="2" fgColor="000000" bgColor="FFFFFF" fontName="Nope Sans" fontSize="11"/>
			<WordsStyle name="C" styleID="3" fgColor="000000" bgColor="FFFFFF" fontName="Courier New" fontSize="8"/>
			<WordsStyle name="D" styleID="4" fgColor="000000" bgColor="FFFFFF" fontName="" fontSize=""/>
			</LexerType></LexerStyles><GlobalStyles>
			<WidgetStyle name="Default Style" styleID="32" fgColor="000000" bgColor="FFFFFF" fontName="Courier New" fontStyle="0" fontSize="10"/>
			</GlobalStyles></NotepadPlus>
			""")
		var asked: [String] = []
		let styles = try NPCLanguageStyles(
			languagesData: Self.model("langs.model.xml"), stylesData: stylers,
			fontInstalled: { name in
				asked.append(name)
				return name == "Fira Code" || name == "Courier New"
			})
		let recorder = RecordingView(target: try makeView())
		try styles.apply(language: "python", to: recorder)

		#expect(recorder.fonts[32] == "Menlo")  // Courier New, even though the host has it
		#expect(recorder.fonts[1] == "Fira Code")
		#expect(recorder.fonts[2] == "Menlo")  // not installed
		#expect(recorder.fonts[3] == "Menlo")
		#expect(recorder.fonts[4] == nil)  // an empty face is not sent
		#expect(!asked.contains("Courier New"))

		#expect(recorder.sizes[32] == 13)  // 10 * 96 / 72 = 13.33
		#expect(recorder.sizes[1] == 12)  // 9 → 12
		#expect(recorder.sizes[2] == 15)  // 11 → 14.67
		#expect(recorder.sizes[3] == 11)  // 8 → 10.67
		#expect(recorder.sizes[4] == nil)  // no size is not sent
		#expect(recorder.target.message(UInt32(Sci.SCI_STYLEGETSIZE), wParam: 32, lParam: 0) == 13)
		// STYLE_DEFAULT reached every style through SCI_STYLECLEARALL.
		#expect(recorder.target.message(UInt32(Sci.SCI_STYLEGETSIZE), wParam: 0, lParam: 0) == 13)
	}

	// MARK: - STYLE-05

	/// STYLE-05: colours that are not six hex digits give what hexStrVal gives (Parameters.cpp:658-673,
	/// 5490-5502): "" is 0 (black), "FFF" is 0x000FFF, and "GGGGGG" is −1, STYLE_NOT_USED.
	@Test func style05EdgeCaseColours() throws {
		let styles = try NPCLanguageStyles(
			languagesData: Self.model("langs.model.xml"),
			stylesData: Self.xml("""
				<NotepadPlus><LexerStyles/><GlobalStyles>
				<WidgetStyle name="Default Style" styleID="32" fgColor="" bgColor="FFF" fontName="Menlo" fontStyle="0" fontSize="10"/>
				</GlobalStyles></NotepadPlus>
				"""),
			fontInstalled: nil)
		#expect(styles.defaultForegroundRGB == 0x000000)
		#expect(styles.defaultBackgroundRGB == 0x000FFF)
		let view = try makeView()
		try styles.apply(language: "normal", to: view)
		#expect(view.message(UInt32(Sci.SCI_STYLEGETFORE), wParam: 32, lParam: 0) == 0)
		#expect(view.message(UInt32(Sci.SCI_STYLEGETBACK), wParam: 32, lParam: 0) == Self.colorRef(0x000FFF))

		let invalid = try NPCLanguageStyles(
			languagesData: Self.model("langs.model.xml"),
			stylesData: Self.xml("""
				<NotepadPlus><LexerStyles/><GlobalStyles>
				<WidgetStyle name="Default Style" styleID="32" fgColor="GGGGGG" bgColor="FFFFFF"/>
				</GlobalStyles></NotepadPlus>
				"""),
			fontInstalled: nil)
		#expect(invalid.defaultForegroundRGB == -1)
		#expect(invalid.defaultBackgroundRGB == 0xFFFFFF)
	}

	// MARK: - Global styles and the line-number margin

	/// performGlobalStyles (ScintillaEditView.cpp:3173-3381) colours the caret line, selection and
	/// caret from the widget styles of the file (STYLE-GLOBAL-1).
	@Test func globalStylesColourTheCaretLineSelectionAndCaret() throws {
		let stylers = try Self.model("stylers.model.xml")
		let globals = try Self.document(stylers)
		func widget(_ name: String, _ attribute: String) throws -> Int {
			let element = try #require(
				try globals.nodes(forXPath: "/NotepadPlus/GlobalStyles/WidgetStyle[@name='\(name)']").first as? XMLElement)
			return try #require(Self.hex(element.attribute(forName: attribute)?.stringValue))
		}
		let view = try makeView()
		try Self.lightStyles().applyGlobalStyles(to: view)
		func element(_ id: Int) -> Int {
			view.message(UInt32(Sci.SCI_GETELEMENTCOLOUR), wParam: UInt(id), lParam: 0) & 0xFFFFFF
		}
		#expect(element(Sci.SC_ELEMENT_CARET_LINE_BACK) == Self.colorRef(try widget("Current line background colour", "bgColor")))
		#expect(element(Sci.SC_ELEMENT_SELECTION_BACK) == Self.colorRef(try widget("Selected text colour", "bgColor")))
		#expect(element(Sci.SC_ELEMENT_CARET) == Self.colorRef(try widget("Caret colour", "fgColor")))
		#expect(view.message(UInt32(Sci.SCI_GETEDGECOLOUR), wParam: 0, lParam: 0) == Self.colorRef(try widget("Edge colour", "fgColor")))
	}

	/// updateLineNumberWidth (ScintillaEditView.cpp:3581-3611): at least three digits, each as wide as
	/// the line-number style's "8", plus 8 pixels.
	@Test func lineNumberMarginIsSizedForThreeDigits() throws {
		let view = try makeView()
		// The width is computed only while some line is on screen (:3584-3585), so the view needs a size.
		view.frame = NSRect(x: 0, y: 0, width: 400, height: 400)
		view.layoutSubtreeIfNeeded()
		#expect(view.message(UInt32(Sci.SCI_LINESONSCREEN), wParam: 0, lParam: 0) > 0)
		try Self.lightStyles().apply(language: "cpp", to: view)
		_ = view.message(UInt32(Sci.SCI_SETMARGINWIDTHN), wParam: 0, lParam: 0)
		try Self.lightStyles().updateLineNumberWidth(of: view)
		let eight = "8".withCString { pointer in
			view.message(UInt32(Sci.SCI_TEXTWIDTH), wParam: UInt(Sci.STYLE_LINENUMBER), lParam: Int(bitPattern: pointer))
		}
		#expect(eight > 0)
		#expect(view.message(UInt32(Sci.SCI_GETMARGINWIDTHN), wParam: 0, lParam: 0) == 8 + 3 * eight)
	}
}
