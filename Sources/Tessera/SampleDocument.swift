import Foundation

/// The C++ document M0 shows: enough token classes to prove Lexilla's cpp lexer is styling.
enum SampleDocument {
	static let source = Data(
		"""
		// Tessera — milestone M0.
		// This text is styled by Notepad++ v8.9.9's own engine: Scintilla 5.6.9 (Cocoa layer),
		// Lexilla 5.5.5 and Notepad++'s Boost.Regex search integration.
		#include <string>
		#include <vector>

		namespace tessera {

		constexpr int kMaxTabs = 8;

		// Counts the words of one line without allocating.
		int countWords(const std::string &line) {
			int words = 0;
			bool inWord = false;
			for (char c : line) {
				const bool space = (c == ' ' || c == '\\t');
				if (!space && !inWord) {
					++words;
				}
				inWord = !space;
			}
			return words;
		}

		}  // namespace tessera

		int main() {
			std::vector<std::string> lines{"alpha beta", "gamma"};
			int total = 0;
			for (const auto &line : lines) {
				total += tessera::countWords(line);
			}
			return total == 3 ? 0 : 1;
		}

		""".utf8)

	/// Keyword list 0 of the cpp lexer. Notepad++ keeps this list in langs.model.xml; M0 proves the
	/// wiring with the C++ core words only.
	static let keywords = [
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
