import AppKit
import Foundation
import SwiftUI
import Testing

@testable import EditorKit
@testable import Tessera

/// The status bar's decisions that do not need pixels (docs/specs/ui-chrome/spec.md, slice 2c): the
/// text and VoiceOver label of each field, which fields fit a width, the values `refreshStatus`
/// reads from the editor, and the two menus, whose items run the menu bar's own actions.
@MainActor
struct StatusBarTests {
	init() {
		_ = NSApplication.shared
	}

	static let english = Locale(identifier: "en_US")

	static let sample = StatusLine(
		languageName: "C++", line: 12, column: 8, position: 1_204,
		selection: StatusLine.Selection(characters: 120, lines: 3), length: 5_310, lineCount: 87,
		eol: .unix, encoding: EncodingState(uniMode: .utf8NoBOM, codePage: -1, hasBOM: false),
		isReadOnly: true)

	// MARK: - Field text

	@Test func eachFieldIsFormattedWithThousandsSeparators() {
		let s = Self.sample
		func text(_ element: StatusElement) -> String? {
			StatusPresentation.text(element, of: s, locale: Self.english)
		}
		#expect(text(.language) == "C++")
		#expect(text(.lineColumn) == "Ln 12, Col 8")
		#expect(text(.selection) == "Sel 120 | 3")
		#expect(text(.position) == "Pos 1,204")
		#expect(text(.length) == "Length 5,310")
		#expect(text(.lines) == "Lines 87")
		#expect(text(.eol) == "Unix (LF)")
		#expect(text(.encoding) == "UTF-8")
		#expect(text(.readOnly) == "Read-Only")
	}

	@Test func selectionAndReadOnlyShowOnlyWhenPresent() {
		var s = Self.sample
		s.selection = nil
		s.isReadOnly = false
		#expect(StatusPresentation.text(.selection, of: s, locale: Self.english) == nil)
		#expect(StatusPresentation.text(.readOnly, of: s, locale: Self.english) == nil)
		#expect(StatusPresentation.accessibilityLabel(.selection, of: s, locale: Self.english) == nil)
		#expect(StatusPresentation.accessibilityLabel(.readOnly, of: s, locale: Self.english) == nil)
	}

	/// `commafyInt` imbues the system locale (Common.cpp:72-78), so the separator follows it.
	@Test func thousandsSeparatorFollowsTheLocaleAsNotepadPlusPlusDoes() {
		#expect(StatusPresentation.commafy(1_204, locale: Self.english) == "1,204")
		#expect(StatusPresentation.commafy(1_234_567, locale: Self.english) == "1,234,567")
		#expect(StatusPresentation.commafy(1_204, locale: Locale(identifier: "pt_BR")) == "1.204")
		#expect(StatusPresentation.commafy(87, locale: Self.english) == "87")
	}

	// MARK: - Accessibility labels

	@Test func eachFieldHasAFullAccessibilityLabel() {
		let s = Self.sample
		func label(_ element: StatusElement) -> String? {
			StatusPresentation.accessibilityLabel(element, of: s, locale: Self.english)
		}
		#expect(label(.language) == "Language: C++")
		#expect(label(.lineColumn) == "Line 12, column 8")
		#expect(label(.selection) == "Selection 120 characters, 3 lines")
		#expect(label(.position) == "Position 1,204")
		#expect(label(.length) == "Length 5,310")
		#expect(label(.lines) == "Lines 87")
		#expect(label(.eol) == "End of line: Unix (LF)")
		#expect(label(.encoding) == "Encoding: UTF-8")
		#expect(label(.readOnly) == "Read-only")
	}

	@Test func singularCountsReadNaturally() {
		var s = Self.sample
		s.selection = StatusLine.Selection(characters: 1, lines: 1)
		#expect(
			StatusPresentation.accessibilityLabel(.selection, of: s, locale: Self.english)
				== "Selection 1 character, 1 line")
	}

	// MARK: - Width

	/// Below 720 pt field 5 (length and lines) hides; below 560 field 4 (position) hides too.
	@Test func narrowWidthsHideTheSizeThenThePosition() {
		var s = Self.sample
		s.isReadOnly = false
		let all: [StatusField] = [.language, .caret, .position, .size, .eol, .encoding]
		#expect(StatusPresentation.visibleFields(width: 1_100, status: s) == all)
		#expect(StatusPresentation.visibleFields(width: 720, status: s) == all)
		#expect(
			StatusPresentation.visibleFields(width: 719.5, status: s)
				== [.language, .caret, .position, .eol, .encoding])
		#expect(
			StatusPresentation.visibleFields(width: 560, status: s)
				== [.language, .caret, .position, .eol, .encoding])
		#expect(
			StatusPresentation.visibleFields(width: 559.5, status: s) == [.language, .caret, .eol, .encoding])
		s.isReadOnly = true
		#expect(
			StatusPresentation.visibleFields(width: 540, status: s)
				== [.language, .caret, .eol, .encoding, .readOnly])
	}

	// MARK: - Values from the editor

	@Test func refreshStatusCarriesTheEditorsValues() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let url = try write("int a;\nint bb;\nint ccc;\n", to: "values.cpp", in: directory)
		_ = try #require(await workspace.open(url: url))
		let editor = workspace.pane(.main).editor

		// Caret on line 2 after "int ": position 11 (0-based), column 5.
		editor.send(Sci.SCI_SETSEL, wParam: 11, lParam: 11)
		app.refreshStatus()
		var status = try #require(app.status)
		#expect(status.languageName == "C++")
		#expect(status.line == 2 && status.column == 5 && status.position == 12)
		#expect(status.selection == nil)
		#expect(status.length == 24 && status.lineCount == 4)
		#expect(status.eol == .unix)
		#expect(status.encoding.uniMode == .utf8NoBOM)
		#expect(!status.isReadOnly)

		// "bb;\nint cc" selected: 10 characters over 2 lines; the caret is at its end.
		editor.send(Sci.SCI_SETSEL, wParam: 11, lParam: 21)
		app.refreshStatus()
		status = try #require(app.status)
		#expect(status.selection == StatusLine.Selection(characters: 10, lines: 2))
		#expect(status.line == 3 && status.column == 7)
	}

	// MARK: - Menus

	@Test func eolMenuListsTheThreeFormatsWithTheCurrentOneChecked() {
		let items = StatusMenus.eolItems(current: .unix)
		#expect(items.map(\.title) == ["Windows (CR LF)", "Macintosh (CR)", "Unix (LF)"])
		#expect(items.map(\.isChecked) == [false, false, true])
	}

	/// The menu bar's "Encode in" and "Convert to" entries, without the two ANSI entries the menu bar
	/// shows disabled (ENC-SYS-1): the spec names four of each.
	@Test func encodingMenuHasTheMenuBarsEnabledEntriesWithTheCurrentModeChecked() {
		let groups = StatusMenus.encodingItems(
			current: EncodingState(uniMode: .utf16LE, codePage: -1, hasBOM: true))
		#expect(groups.count == 2)
		#expect(groups[0].map(\.title) == EncodingMenuEntry.encodeIn.map(\.title))
		#expect(groups[1].map(\.title) == EncodingMenuEntry.convertTo.map(\.title))
		#expect(
			groups[0].map(\.title)
				== ["Encode in UTF-8", "Encode in UTF-8-BOM", "Encode in UTF-16 BE BOM", "Encode in UTF-16 LE BOM"])
		#expect(
			groups[1].map(\.title)
				== ["Convert to UTF-8", "Convert to UTF-8-BOM", "Convert to UTF-16 BE BOM", "Convert to UTF-16 LE BOM"])
		#expect(groups[0].map(\.isChecked) == [false, false, false, true])
		// "Convert to" entries are actions, never checked.
		#expect(groups[1].allSatisfy { !$0.isCheckable })

		// A code-page document is in none of the four modes.
		let codePage = StatusMenus.encodingItems(
			current: EncodingState(uniMode: .utf8NoBOM, codePage: 932, hasBOM: false))
		#expect(codePage[0].allSatisfy { !$0.isChecked })
	}

	@Test func choosingAnEOLItemConvertsTheActiveBuffer() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: try write("a\nb\n", to: "eol.txt", in: directory)))
		try #require(buffer.eol == .unix)

		let item = try #require(StatusMenus.eolItems(current: buffer.eol).first { $0.title == "Windows (CR LF)" })
		await item.run(app)

		#expect(buffer.eol == .windows)
		#expect(buffer.text == Data("a\r\nb\r\n".utf8))
		#expect(app.status?.eol == .windows)
	}

	/// Each encoding item does exactly what its Encoding-menu entry does: the same file, one changed
	/// through the status-bar item and one through the menu bar's action, ends in the same state.
	@Test func choosingAnEncodingItemDoesWhatTheEncodingMenuDoes() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let text = "caf\u{e9} na\u{ef}ve\n"

		for (group, index) in [(0, 1), (1, 3), (1, 1)] {
			let viaStatus = AppModel(
				decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
			let viaMenu = AppModel(
				decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
			let a = try #require(
				await viaStatus.workspace?.open(url: try write(text, to: "s\(group)\(index).txt", in: directory)))
			let b = try #require(
				await viaMenu.workspace?.open(url: try write(text, to: "m\(group)\(index).txt", in: directory)))

			let item = StatusMenus.encodingItems(current: a.encoding)[group][index]
			await item.run(viaStatus)
			if group == 0 {
				await viaMenu.encodeActive(in: EncodingMenuEntry.encodeIn[index].mode)
			} else {
				viaMenu.convertActive(to: EncodingMenuEntry.convertTo[index].mode)
			}

			#expect(a.encoding == b.encoding, "\(item.title)")
			#expect(a.text == b.text, "\(item.title)")
			#expect(a.isDirty == b.isDirty, "\(item.title)")
			// The entry did something: the state differs from the file as opened (UTF-8).
			#expect(a.encoding.uniMode != .utf8NoBOM, "\(item.title)")
		}
	}

	/// The status-bar menus go through the menu bar's guarded actions, so while a question owns the
	/// workspace they are refused exactly like the menu bar's entries.
	@Test func statusMenusAreRefusedWhileTheWorkspaceIsAsking() async throws {
		let directory = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: directory) }
		let app = AppModel(decisions: SnapshotTests.decliningDecisions, prompts: SnapshotTests.decliningPrompts, modelsDirectory: SnapshotTests.modelsDirectory)
		let workspace = try #require(app.workspace)
		let buffer = try #require(await workspace.open(url: try write("a\nb\n", to: "gate.txt", in: directory)))

		let quit = try #require(app.beginQuit())
		try #require(workspace.isAsking)
		await StatusMenus.eolItems(current: buffer.eol)[0].run(app)
		for group in StatusMenus.encodingItems(current: buffer.encoding) {
			for item in group { await item.run(app) }
		}
		#expect(buffer.eol == .unix)
		#expect(buffer.encoding.uniMode == .utf8NoBOM)
		#expect(buffer.text == Data("a\nb\n".utf8))
		_ = await quit()
		#expect(!workspace.isAsking)
	}

	// MARK: - Fixtures

	private func temporaryDirectory() throws -> URL {
		let directory = FileManager.default.temporaryDirectory
			.appendingPathComponent("TesseraStatus-\(UUID().uuidString)", isDirectory: true)
		try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
		return directory
	}

	private func write(_ text: String, to name: String, in directory: URL) throws -> URL {
		let url = directory.appendingPathComponent(name)
		try Data(text.utf8).write(to: url)
		return url
	}
}
