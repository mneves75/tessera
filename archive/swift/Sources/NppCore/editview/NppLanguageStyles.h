/* One languages file and one styles file, read by the extract, behind a C++ interface that names no
 * Notepad++ type (ADR 0009).
 *
 * This is Tessera's code, not an extract: it parses the caller's bytes, holds the compat
 * NppParameters they fill, and calls the extracted functions with that instance current. The
 * Objective-C++ bridge (NPCStyles.mm) uses only this header, because Notepad++'s `Style` cannot share
 * a translation unit with Foundation (ScintillaHost.h says why).
 */

#pragma once

#include "ScintillaHost.h"

#include <cstddef>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

class NppParameters;

class NppLanguageStyles final
{
public:
	enum class LoadResult
	{
		ok,
		malformedLanguages,  // pugixml refused the languages bytes
		malformedStyles      // pugixml refused the styles bytes
	};

	/// Parses both files with NppXml::loadFile's flags and feeds them to feedKeyWordsParameters and
	/// feedStylerArray. Null, with `result` and `message` set, when either is not well-formed XML.
	static std::unique_ptr<NppLanguageStyles> load(
		const void* languagesBytes, size_t languagesLength,
		const void* stylesBytes, size_t stylesLength,
		std::function<bool(const std::wstring& fontName)> isFontInstalled,
		LoadResult* result, std::string* message);

	~NppLanguageStyles();
	NppLanguageStyles(const NppLanguageStyles&) = delete;
	NppLanguageStyles& operator=(const NppLanguageStyles&) = delete;

	/// The `name` of every `<Language>` read, in file order.
	std::vector<std::wstring> languageNames() const;

	/// Buffer::setFileName's language, then detectLanguageFromTextBeginning while that is plain text
	/// and `bytes` is not null. The answer is the language's langs.xml name.
	std::wstring languageNameForFile(const std::wstring& fileName, const unsigned char* bytes, size_t length);

	/// The `_langNameInfoArray` row for a langs.xml name. False when the table has no such name.
	static bool tableRow(const std::wstring& languageName, std::wstring* shortName, std::wstring* longName, std::string* lexerName);

	/// The `lang` session.xml stores for a langs.xml name: the Language menu's text for it
	/// (Notepad_plus::getLangFromMenu). A name the table does not know is plain text's.
	std::wstring sessionName(const std::wstring& languageName);

	/// The langs.xml name of the language a stored `lang` names: the menu item with exactly that text,
	/// as the main view's restore reads it (NppIO.cpp:2573-2590). Plain text when no item has it.
	std::wstring languageForSessionName(const std::wstring& sessionName);

	/// The Default Style widget (styleID 32) as read: colours as 0xRRGGBB, -1 when absent.
	struct DefaultStyle
	{
		long foregroundRGB = -1;
		long backgroundRGB = -1;
		std::wstring fontName;
		int fontSize = -1;
	};
	DefaultStyle defaultStyle() const;

	/// ScintillaEditView::defineDocType for the language with this langs.xml name (plain text when the
	/// table does not know it), performGlobalStyles, and updateLineNumberWidth, on `host`.
	void applyLanguage(ScintillaHost& host, const std::wstring& languageName);
	void applyGlobalStyles(ScintillaHost& host);
	void updateLineNumberWidth(ScintillaHost& host);

private:
	NppLanguageStyles();

	// Applying a language writes one field back into the parsed styles, as upstream does
	// (defineDocType forces the Default Style's colorStyle, ScintillaEditView.cpp:1756), and a host
	// callback may re-enter on the same thread, so every use holds this recursive lock.
	mutable std::recursive_mutex _lock;
	std::unique_ptr<NppParameters> _params;
};
