// The golden recorder (ADR 0017, "The lexer-setup recorder"). Tessera's code, run only by
// tools/gen_lexer_goldens.py, never by the app or by cargo.
//
// It loads one languages file and one styles file into the archived extract
// (tools/gen_lexer_goldens/oracle/editview, NppLanguageStyles), applies each language named on
// standard input with ScintillaEditView::defineDocType, and prints every Scintilla message the
// extract sends, in order. Lexers come from crates/lexilla's bridge (bridge.cxx), so a lexer name
// is checked and SCI_ALLOCATESUBSTYLES is answered by the real lexer. Each language gets a new
// host and a new lexer.
//
//   recorder <langs.xml> <stylers.xml>    < one language name per line
//
// Output: for each language "== <name> <lexerID>" (the _langNameInfoArray row), then one line per
// message. A string argument follows a tab, escaped onto one line; every output byte
// comes from the inputs or from this file, so the output is stable.

#include "NppLanguageStyles.h"
#include "ScintillaHost.h"

#include <Scintilla.h>

#include <cstdint>
#include <cstdio>
#include <fstream>
#include <iostream>
#include <iterator>
#include <string>
#include <vector>

extern "C" {
struct TesseraLexilla;
const char *tl_last_error() noexcept;
int tl_new(const char *lexerName, const char *text, size_t length, TesseraLexilla **out) noexcept;
void tl_free(TesseraLexilla *handle) noexcept;
int tl_allocate_sub_styles(TesseraLexilla *handle, int base, int count, int *first) noexcept;
}

namespace
{
	std::string readFile(const char* path)
	{
		std::ifstream in(path, std::ios::binary);
		if (!in)
		{
			std::fprintf(stderr, "recorder: cannot read %s\n", path);
			std::exit(2);
		}
		return std::string(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
	}

	std::string narrow(const std::wstring& text)
	{
		std::string out;
		for (wchar_t c : text)
		{
			if (c > 0x7F)
			{
				std::fprintf(stderr, "recorder: non-ASCII language name\n");
				std::exit(2);
			}
			out.push_back(static_cast<char>(c));
		}
		return out;
	}

	/// A string argument on one line: backslash, tab, CR and LF as \\, \t, \r and \n.
	std::string escaped(const char* text)
	{
		if (!text)
			return "<null>";
		std::string out;
		for (const char* c = text; *c; ++c)
		{
			switch (*c)
			{
				case '\\': out += "\\\\"; break;
				case '\t': out += "\\t"; break;
				case '\r': out += "\\r"; break;
				case '\n': out += "\\n"; break;
				default: out.push_back(*c);
			}
		}
		return out;
	}

	const char* name(unsigned int msg)
	{
		switch (msg)
		{
			case SCI_SETILEXER: return "SETILEXER";
			case SCI_SETKEYWORDS: return "SETKEYWORDS";
			case SCI_SETPROPERTY: return "SETPROPERTY";
			case SCI_ALLOCATESUBSTYLES: return "ALLOCATESUBSTYLES";
			case SCI_SETIDENTIFIERS: return "SETIDENTIFIERS";
			case SCI_STYLECLEARALL: return "STYLECLEARALL";
			case SCI_STYLESETFORE: return "STYLESETFORE";
			case SCI_STYLESETBACK: return "STYLESETBACK";
			case SCI_STYLESETFONT: return "STYLESETFONT";
			case SCI_STYLESETBOLD: return "STYLESETBOLD";
			case SCI_STYLESETITALIC: return "STYLESETITALIC";
			case SCI_STYLESETUNDERLINE: return "STYLESETUNDERLINE";
			case SCI_STYLESETSIZE: return "STYLESETSIZE";
			case SCI_STYLESETEOLFILLED: return "STYLESETEOLFILLED";
			case SCI_STYLESETVISIBLE: return "STYLESETVISIBLE";
			case SCI_SETWORDCHARS: return "SETWORDCHARS";
			case SCI_SETMARGINWIDTHN: return "SETMARGINWIDTHN";
			case SCI_INDICSETFORE: return "INDICSETFORE";
			case SCI_SETTABWIDTH: return "SETTABWIDTH";
			case SCI_SETUSETABS: return "SETUSETABS";
			case SCI_SETBACKSPACEUNINDENTS: return "SETBACKSPACEUNINDENTS";
			case SCI_GETINDENTATIONGUIDES: return "GETINDENTATIONGUIDES";
			case SCI_SETINDENTATIONGUIDES: return "SETINDENTATIONGUIDES";
			default: return nullptr;
		}
	}

	class RecordingHost final : public ScintillaHost
	{
	public:
		~RecordingHost() override
		{
			if (_lexer)
				tl_free(_lexer);
		}

		intptr_t message(unsigned int msg, uintptr_t wParam, intptr_t lParam) override
		{
			const char* label = name(msg);
			if (!label)
			{
				std::printf("MSG %u %llu %lld\n", msg, static_cast<unsigned long long>(wParam), static_cast<long long>(lParam));
				return 0;
			}
			const char* text = reinterpret_cast<const char*>(lParam);
			switch (msg)
			{
				case SCI_SETKEYWORDS:
				case SCI_SETIDENTIFIERS:
				case SCI_STYLESETFONT:
				case SCI_SETWORDCHARS:
					std::printf("%s %llu\t%s\n", label, static_cast<unsigned long long>(wParam), escaped(text).c_str());
					return 0;
				case SCI_SETPROPERTY:
					std::printf("%s %s\t%s\n", label, escaped(reinterpret_cast<const char*>(wParam)).c_str(), escaped(text).c_str());
					return 0;
				case SCI_ALLOCATESUBSTYLES:
				{
					// ScintillaBase answers through the lexer; with none it answers -1
					// (ScintillaBase.cxx, LexState::AllocateSubStyles).
					int first = -1;
					if (_lexer && tl_allocate_sub_styles(_lexer, static_cast<int>(wParam), static_cast<int>(lParam), &first) != 0)
					{
						std::fprintf(stderr, "recorder: %s\n", tl_last_error());
						std::exit(2);
					}
					std::printf("%s %llu %lld -> %d\n", label, static_cast<unsigned long long>(wParam), static_cast<long long>(lParam), first);
					return first;
				}
				default:
					std::printf("%s %llu %lld\n", label, static_cast<unsigned long long>(wParam), static_cast<long long>(lParam));
					return 0;
			}
		}

		bool createLexer(const char* lexerName) override
		{
			if (_lexer)
			{
				tl_free(_lexer);
				_lexer = nullptr;
			}
			const int status = tl_new(lexerName, "", 0, &_lexer);
			if (status == 2)
			{
				std::printf("CREATELEXER %s -> unknown\n", lexerName);
				return false;
			}
			if (status != 0)
			{
				std::fprintf(stderr, "recorder: %s\n", tl_last_error());
				std::exit(2);
			}
			std::printf("CREATELEXER %s\n", lexerName);
			return true;
		}

	private:
		TesseraLexilla* _lexer = nullptr;
	};
}

int main(int argc, char** argv)
{
	if (argc != 3)
	{
		std::fprintf(stderr, "usage: recorder <langs.xml> <stylers.xml> < names\n");
		return 2;
	}
	const std::string langs = readFile(argv[1]);
	const std::string styles = readFile(argv[2]);
	NppLanguageStyles::LoadResult result{};
	std::string error;
	auto loaded = NppLanguageStyles::load(langs.data(), langs.size(), styles.data(), styles.size(), nullptr, &result, &error);
	if (!loaded)
	{
		std::fprintf(stderr, "recorder: %s\n", error.c_str());
		return 2;
	}
	std::string line;
	while (std::getline(std::cin, line))
	{
		const std::wstring wide(line.begin(), line.end());
		std::string lexerID;
		if (!NppLanguageStyles::tableRow(wide, nullptr, nullptr, &lexerID))
		{
			// applyLanguage would fall back to plain text and record a valid-looking golden for
			// another language.
			std::fprintf(stderr, "recorder: %s is not in _langNameInfoArray\n", line.c_str());
			return 2;
		}
		std::printf("== %s %s\n", narrow(wide).c_str(), lexerID.c_str());
		RecordingHost host;
		loaded->applyLanguage(host, wide);
	}
	return 0;
}
