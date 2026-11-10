import Foundation

/// Which Lexilla lexer a file gets.
///
/// M1 keeps only M0's cpp lexer: Notepad++'s full `langs.model.xml` table arrives with M4, so any
/// other file opens as plain text (`L_TEXT`) meanwhile.
public enum LanguageCatalog {
	/// The lexer name Lexilla expects, or nil for plain text.
	public static func lexerName(forFileNamed name: String?) -> String? {
		guard let name else { return nil }
		switch (name as NSString).pathExtension.lowercased() {
		case "c", "cc", "cpp", "h", "hpp":
			return "cpp"
		default:
			return nil
		}
	}

	/// The language name a session stores for this file (`langs.xml`'s name, Parameters.cpp:4871).
	/// Notepad++ calls plain text "Normal Text".
	public static func displayName(forFileNamed name: String?) -> String {
		lexerName(forFileNamed: name) == "cpp" ? "C++" : "Normal Text"
	}

	/// The lexer a session's language name asks for, nil for plain text (the names M1 knows).
	public static func lexerName(forLanguageName name: String) -> String? {
		switch name {
		case "C++", "cpp": "cpp"
		default: nil
		}
	}

	/// Keyword list 0 of the cpp lexer. Notepad++ keeps this list in langs.model.xml; M1 carries the
	/// C++ core words so the cpp files it styles look like M0's.
	public static let cppKeywords = [
		"alignas", "alignof", "and", "asm", "auto", "bool", "break", "case", "catch", "char",
		"class", "const", "constexpr", "const_cast", "continue", "decltype", "default", "delete",
		"do", "double", "else", "enum", "explicit", "export", "extern", "false", "float", "for",
		"friend", "goto", "if", "inline", "int", "long", "mutable", "namespace", "new", "noexcept",
		"not", "nullptr", "operator", "or", "private", "protected", "public", "register",
		"reinterpret_cast", "return", "short", "signed", "sizeof", "static", "static_assert",
		"static_cast", "struct", "switch", "template", "this", "throw", "true", "try", "typedef",
		"typeid", "typename", "union", "unsigned", "using", "virtual", "void", "volatile",
		"wchar_t", "while",
	]
}
