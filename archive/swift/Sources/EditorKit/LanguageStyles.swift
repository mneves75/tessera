import AppKit
import Foundation
import NppCore
import NppEngine

/// The engine view answers both methods of NppCore's messaging protocol with these exact selectors,
/// so the extracted lexer setup talks to it directly (ADR 0009).
extension NPEEditorView: @retroactive NPCScintillaMessaging {}

/// Which styles file colours the views (STYLE-APPEAR-1).
public enum Appearance: Sendable, Equatable {
	case light
	case dark
}

/// What a document or a view was last set up for: a language in one appearance.
struct LanguageStyling: Equatable {
	let language: String
	let appearance: Appearance
}

/// Notepad++'s languages and styles for both appearances: `langs.model.xml` with
/// `stylers.model.xml` for light and with `themes/DarkModeDefault.xml` for dark, parsed once by the
/// extracted readers (ADR 0009, 02-formats/langs.md, 02-formats/stylers.md).
///
/// Languages are named by their `langs.xml` name ("cpp", "python", "normal"). A missing, unreadable
/// or malformed file leaves every file plain text with Scintilla's built-in style, and logs one
/// error (langs.md and stylers.md, "Edge cases").
@MainActor
public final class LanguageStyles {
	public static let languagesFileName = "langs.model.xml"
	public static let lightStylesFileName = "stylers.model.xml"
	public static let darkStylesFileName = "DarkModeDefault.xml"

	private let light: NPCLanguageStyles
	private let dark: NPCLanguageStyles
	/// False when a model file was missing, unreadable or malformed. Then no rule picks a language:
	/// every file and every session entry is plain text, with the `null` lexer (langs.md "Blank",
	/// stylers.md "Edge cases").
	let isLoaded: Bool

	private init(light: NPCLanguageStyles, dark: NPCLanguageStyles, isLoaded: Bool) {
		self.light = light
		self.dark = dark
		self.isLoaded = isLoaded
	}

	/// The styles in `directory`, which holds the three model files. Both objects are immutable, so
	/// every workspace reading the same directory shares one parse (and one logged error).
	public static func load(from directory: URL) -> LanguageStyles {
		let key = directory.standardizedFileURL.path
		if let cached = cache[key] {
			return cached
		}
		let styles = read(directory)
		cache[key] = styles
		return styles
	}

	private static var cache: [String: LanguageStyles] = [:]

	private static func read(_ directory: URL) -> LanguageStyles {
		do {
			let languages = try Data(contentsOf: directory.appendingPathComponent(languagesFileName))
			let lightStyles = try Data(contentsOf: directory.appendingPathComponent(lightStylesFileName))
			let darkStyles = try Data(contentsOf: directory.appendingPathComponent(darkStylesFileName))
			return LanguageStyles(
				light: try NPCLanguageStyles(
					languagesData: languages, stylesData: lightStyles, fontInstalled: isInstalled),
				dark: try NPCLanguageStyles(
					languagesData: languages, stylesData: darkStyles, fontInstalled: isInstalled),
				isLoaded: true)
		} catch {
			NSLog(
				"Tessera: the language and style files in %@ could not be read, so every file is plain text: %@",
				directory.path, error.localizedDescription)
			let empty = Data("<NotepadPlus/>".utf8)
			// A well-formed file without languages or styles is never refused (NppCore.h).
			guard let none = try? NPCLanguageStyles(languagesData: empty, stylesData: empty, fontInstalled: nil)
			else {
				preconditionFailure("NppCore refused an empty, well-formed languages file")
			}
			return LanguageStyles(light: none, dark: none, isLoaded: false)
		}
	}

	/// STYLE-FONT-1's host question, answered from the installed font families, read once.
	private static let installedFamilies = Set(NSFontManager.shared.availableFontFamilies)

	private static let isInstalled: (String) -> Bool = { name in
		installedFamilies.contains(name)
	}

	/// The styles object for one appearance.
	public func styles(for appearance: Appearance) -> NPCLanguageStyles {
		appearance == .light ? light : dark
	}

	/// The language Notepad++ gives a file from its name, then from its first bytes while that is still
	/// plain text (LANG-EXT-*, LANG-NAME-1, LANG-HEAD-1). Both appearances read the same languages
	/// file, so either answers. Without the model files every file is plain text: the exact-name and
	/// first-line rules are code, so they are bypassed here rather than left to the empty tables.
	public func languageName(forFileName fileName: String, firstBytes: Data?) -> String {
		guard isLoaded else { return Self.plainText }
		return light.languageName(forFileName: fileName, firstBytes: firstBytes)
	}

	/// What the status bar shows: the language's short name ("C++", "Normal text").
	public func shortName(forLanguage language: String) -> String {
		light.shortName(forLanguage: language) ?? language
	}

	/// The *Default Style* background of an appearance as 0xRRGGBB, which the active tab takes
	/// (STYLE-TAB-1). Without one, the editor shows Scintilla's built-in white.
	public func defaultBackgroundRGB(for appearance: Appearance) -> Int {
		let rgb = styles(for: appearance).defaultBackgroundRGB
		return rgb == -1 ? 0xFFFFFF : rgb
	}

	// MARK: - session.xml

	/// The name a session stores for a language, and back: Notepad++'s English Language menu text
	/// (`getLangFromMenu`, Notepad_plus.cpp:7387-7404, and `getLangFromMenuName`, :7360). A stored
	/// value no menu item has reads as plain text. Both appearances answer the same.
	public func sessionName(forLanguage language: String) -> String {
		light.sessionName(forLanguage: language)
	}

	public func language(forSessionName name: String) -> String {
		// Without the model files a session's language reads as plain text too; the stored value is
		// kept for write-back, because it no longer reads back (Buffer.unreadSessionLanguage).
		guard isLoaded else { return Self.plainText }
		return light.language(forSessionName: name)
	}

	/// The `langs.xml` name of plain text.
	public static let plainText = "normal"
}
