import Foundation

/// The *default code page* of ENC-SYS-1: the code page a file is converted from when it has no BOM,
/// is not UTF-16, is not valid UTF-8 and uchardet had no answer
/// (`defaultCodepage()`, Parameters.h:1706-1715, used at Buffer.cpp:2333).
///
/// Windows derives it from the system locale's ANSI code page. macOS has no such value, so Tessera
/// takes the first preferred language and the Windows locale defaults, exactly as the table in
/// docs/spec/05-encodings.md (ENC-SYS-1) lists them. A user preference overrides it in M7.
public enum DefaultCodePage {
	/// Code page → the language identifiers Windows gives that code page, in the spec's order.
	public static let table: [(codePage: Int, languages: [String])] = [
		(1250, ["cs", "hu", "pl", "ro", "hr", "sk", "sl", "sq", "bs", "sr-Latn"]),
		(1251, ["ru", "uk", "be", "bg", "mk", "sr-Cyrl", "kk", "ky", "tt", "mn"]),
		(1253, ["el"]),
		(1254, ["tr", "az"]),
		(1255, ["he"]),
		(1256, ["ar", "fa", "ur"]),
		(1257, ["et", "lv", "lt"]),
		(1258, ["vi"]),
		(874, ["th"]),
		(932, ["ja"]),
		(936, ["zh-Hans"]),
		(949, ["ko"]),
		(950, ["zh-Hant"]),
		(1252, ["en"]),
	]

	/// Every language the table names outside the 1252 row, so the fallback stays one place.
	public static var namedLanguages: [String] {
		table.filter { $0.codePage != 1252 }.flatMap(\.languages)
	}

	/// The code page for a language identifier such as "pt-BR", "zh-Hans-CN" or "sr_Latn_RS".
	///
	/// A script subtag wins when the table has one ("zh-Hans" before "zh"), then the bare language.
	/// Anything the table does not name, and an empty identifier, is 1252 — the spec's last row.
	public static func codePage(forLanguageIdentifier identifier: String) -> Int {
		let normalized = identifier.replacingOccurrences(of: "_", with: "-").lowercased()
		let subtags = normalized.split(separator: "-").map(String.init)
		guard let language = subtags.first, !language.isEmpty else { return 1252 }

		// A script is a four-letter subtag right after the language ("zh-hans-cn", "sr-latn-rs").
		if subtags.count > 1, subtags[1].count == 4 {
			let languageAndScript = "\(language)-\(subtags[1])"
			if let match = lookup(languageAndScript) {
				return match
			}
		}
		return lookup(language) ?? 1252
	}

	/// The code page of the first macOS preferred language.
	public static var current: Int {
		codePage(forLanguageIdentifier: Locale.preferredLanguages.first ?? "")
	}

	private static func lookup(_ key: String) -> Int? {
		for row in table where row.languages.contains(where: { $0.lowercased() == key }) {
			return row.codePage
		}
		return nil
	}
}
