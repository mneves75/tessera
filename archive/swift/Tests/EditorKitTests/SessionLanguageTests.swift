import AppKit
import Foundation
import NppCore
import Testing

@testable import EditorKit

/// `session.xml` stores a file's language as Notepad++'s Language menu text and reads it back through
/// that menu (M4a T3; `Notepad_plus::getLangFromMenu`, Notepad_plus.cpp:7387-7404, and
/// `getLangFromMenuName`, :7360, with `menuID2LangType`, :4153; 02-formats/langs.md, "Names of a
/// language").
@MainActor
struct SessionLanguageTests {
	init() {
		_ = NSApplication.shared
	}

	@MainActor
	private struct Fixture {
		let root: URL
		let directory: SettingsDirectory
		let workspace: Workspace
		let controller: SessionController
	}

	private func fixture() throws -> Fixture {
		let root = try TestSupport.temporaryDirectory()
		let directory = SettingsDirectory(url: root.appendingPathComponent("settings", isDirectory: true))
		try directory.createIfNeeded()
		let controller = SessionController(directory: directory)
		try controller.prepareDirectories()
		controller.settings.enablesSessionSnapshot = false  // a plain session, no payloads
		return Fixture(root: root, directory: directory, workspace: try TestSupport.workspace(), controller: controller)
	}

	private func relaunch(_ fixture: Fixture) throws -> (Workspace, SessionController) {
		let controller = SessionController(directory: fixture.directory)
		try controller.prepareDirectories()
		controller.settings.enablesSessionSnapshot = false
		return (try TestSupport.workspace(), controller)
	}

	private func open(_ name: String, _ text: String, in fixture: Fixture) async throws -> Buffer {
		let url = try TestSupport.write(text, to: name, in: fixture.root)
		return try #require(await fixture.workspace.open(url: url))
	}

	private func languages(of session: NPCSessionData) -> [String: String] {
		var names: [String: String] = [:]
		for entry in session.mainViewFiles + session.subViewFiles {
			names[(entry.fileName as NSString).lastPathComponent] = entry.languageName
		}
		return names
	}

	/// Writes a session holding one file whose `lang` is `lang`, then restores it in a new workspace.
	private func restore(_ name: String, _ text: String, lang: String, in fixture: Fixture) async throws
		-> (Workspace, SessionController, Buffer)
	{
		_ = try await open(name, text, in: fixture)
		let session = fixture.controller.captureSession(of: fixture.workspace)
		let entry = try #require(session.mainViewFiles.first { $0.fileName.hasSuffix(name) })
		entry.languageName = lang
		try fixture.controller.session.write(session)

		let (workspace, controller) = try relaunch(fixture)
		try #require(await controller.restore(into: workspace) != nil)
		let buffer = try #require(workspace.main.buffers.compactMap { workspace.store.buffer(id: $0) }
			.first { $0.fileURL?.lastPathComponent == name })
		return (workspace, controller, buffer)
	}

	// MARK: - Writing

	/// The Language menu's text is stored: `Python`, `Shell`, and `None (Normal Text)` for an untitled
	/// document (Notepad_plus.rc, the Language menu; Parameters.cpp:8548 maps the language to its item).
	@Test func aCapturedSessionStoresTheLanguageMenuText() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let untitled = try #require(fixture.workspace.activeBuffer)
		try #require(untitled.isUntitled)
		// An empty untitled document is not stored at all (Notepad_plus.cpp:6607-6608).
		try untitled.editor.setText(Data("notes\n".utf8))
		_ = try await open("script.py", "def f():\n    pass\n", in: fixture)
		_ = try await open("run.sh", "echo hi\n", in: fixture)

		let names = languages(of: fixture.controller.captureSession(of: fixture.workspace))
		#expect(names["script.py"] == "Python")
		#expect(names["run.sh"] == "Shell")
		#expect(names[untitled.name] == "None (Normal Text)")
	}

	// MARK: - Reading

	/// `lang="Shell"` names the Language menu's Shell item, which is bash (menuID2LangType,
	/// Notepad_plus.cpp:4153).
	@Test func aSessionWithShellRestoresABashBuffer() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let (_, _, buffer) = try await restore("notes.txt", "echo hi\n", lang: "Shell", in: fixture)
		#expect(buffer.languageName == "bash")
	}

	/// A value the menu does not have restores plain text (NppIO.cpp:2573-2590) and is written back
	/// unchanged while the buffer's language stays as restored, so a value from another build or a
	/// user-defined language is not lost by a round trip through Tessera.
	@Test func anUnknownLanguageRestoresPlainTextAndSurvivesARewrite() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let (workspace, controller, buffer) = try await restore(
			"script.py", "def f():\n    pass\n", lang: "My Language", in: fixture)
		#expect(buffer.languageName == "normal")
		#expect(languages(of: controller.captureSession(of: workspace))["script.py"] == "My Language")

		// Once the language changes, the buffer's own language is what is stored.
		buffer.setLanguageName("python")
		#expect(languages(of: controller.captureSession(of: workspace))["script.py"] == "Python")
	}

	/// Names compare exactly, as `lstrcmp` does on the menu text: neither a short name that differs
	/// from the menu text nor a `langs.xml` name is a session name.
	@Test func onlyTheExactMenuTextIsASessionName() async throws {
		let fixture = try fixture()
		defer { try? FileManager.default.removeItem(at: fixture.root) }
		let (workspace, controller, buffer) = try await restore(
			"notes.txt", "x\n", lang: "Normal text", in: fixture)
		#expect(buffer.languageName == "normal")
		#expect(languages(of: controller.captureSession(of: workspace))["notes.txt"] == "Normal text")
	}

	// MARK: - Every language

	/// Every language of `langs.model.xml` has a menu text that reads back as that language, with the
	/// two exceptions upstream itself has:
	/// - `javascript` (L_JS_EMBEDDED) shares the JavaScript item with `javascript.js` (L_JAVASCRIPT)
	///   (Parameters.cpp:8567-8569), and that item reads back as L_JAVASCRIPT (Notepad_plus.cpp:4153);
	/// - `searchResult` has no menu item (`id = -1`, Parameters.cpp:8791-8792), so its text is empty, and an
	///   empty text names no item and reads back as plain text.
	@Test func everyModelLanguageRoundTripsThroughItsSessionName() throws {
		let styles = LanguageStyles.load(from: TestSupport.modelsDirectory)
		let exceptions = ["javascript": "javascript.js", "searchResult": "normal"]
		var seen: [String: String] = [:]
		for language in styles.styles(for: .light).languageNames {
			let name = styles.sessionName(forLanguage: language)
			#expect(styles.language(forSessionName: name) == (exceptions[language] ?? language), "\(language) as \(name)")
			if exceptions[language] == nil {
				#expect(seen[name] == nil, "\(language) and \(seen[name] ?? "") share \(name)")
				seen[name] = language
			}
		}
		#expect(styles.sessionName(forLanguage: "normal") == "None (Normal Text)")
		#expect(styles.sessionName(forLanguage: "cpp") == "C++")
		#expect(styles.sessionName(forLanguage: "nfo") == "MS-DOS Style")
		#expect(styles.sessionName(forLanguage: "fortran77") == "Fortran (fixed form)")
		#expect(styles.sessionName(forLanguage: "searchResult") == "")
		#expect(styles.language(forSessionName: "None (Normal Text)") == "normal")
		#expect(styles.language(forSessionName: "python") == "normal")
		#expect(styles.language(forSessionName: "Normal text") == "normal")
		#expect(styles.language(forSessionName: "User-Defined") == "normal")
		#expect(styles.language(forSessionName: "") == "normal")
	}
}
