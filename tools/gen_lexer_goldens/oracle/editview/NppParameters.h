/* The compat NppParameters for the languages-and-styles extract (ADR 0009).
 *
 * Upstream's NppParameters (class NppParameters, Parameters.h:1401) is the process-wide owner of every setting. This
 * class keeps only what the extracted readers, language choice and lexer setup touch:
 *
 *   - the parsed languages (`_langList`, `_nbLang`, Parameters.h:1823-1824) and styles
 *     (`_lexerStylerVect`, `_widgetStyleArray`, Parameters.h:1850-1851);
 *   - `ScintillaViewParams` and the `NppGUI` fields those functions read, at Notepad++'s defaults
 *     (NppStyleTypes.h names each source line);
 *   - the accessors those functions call, copied as written (Parameters.h:1445-1466, 1512-1533);
 *   - `langTypeToCommandID` (Parameters.h:1680), which maps a language to its Language menu command;
 *   - the reader members, whose bodies are in NppParameters.cpp.
 *
 * Two Win32 or singleton accesses change, each marked where it stands:
 *
 *   - `getInstance()` answers the instance the caller made current with `NppParameters::Scope`,
 *     instead of a process singleton: Tessera holds one instance per styles file (light and dark,
 *     STYLE-APPEAR-1), and the extracted bodies, static ones included, keep calling getInstance().
 *   - `isInFontList()` asks the host, which knows the installed faces, instead of a font list
 *     enumerated with Win32's EnumFontFamiliesEx (STYLE-FONT-1).
 */

#pragma once

#include "NppStyleTypes.h"

#include <functional>
#include <memory>
#include <string>

// Parameters.h:1363
inline constexpr int NB_LANG = 100;

class NppParameters final
{
public:
	NppParameters() = default;
	NppParameters(const NppParameters&) = delete;
	NppParameters& operator=(const NppParameters&) = delete;

	// upstream Parameters.h:1417-1419: the process singleton becomes the instance made current by a
	// Scope on this thread. Calling it with none current is a programming error.
	static NppParameters& getInstance();

	/// Makes `params` the answer of getInstance() on this thread until the scope ends, then restores
	/// the instance that was current before, so a nested scope (a host callback that applies the
	/// other appearance) leaves the outer one intact.
	class Scope final
	{
	public:
		explicit Scope(NppParameters& params) noexcept;
		~Scope();
		Scope(const Scope&) = delete;
		Scope& operator=(const Scope&) = delete;
	private:
		NppParameters* _previous = nullptr;
	};

	// Parameters.h:1421
	static LangType getLangIDFromStr(const wchar_t *langName);

	// Parameters.h:1431; upstream sets it to L_EXTERNAL plus the external lexers it loaded
	// (Parameters.cpp:1300). External lexers are M4, so it stays L_EXTERNAL.
	int L_END = L_EXTERNAL;

	// Parameters.h:1433-1435
	NppGUI & getNppGUI() {
		return _nppGUI;
	}

	// Parameters.h:1445-1466
	const char* getWordList(LangType langID, int typeIndex) const {
		const Lang* pLang = getLangFromID(langID);
		if (!pLang) return nullptr;

		return pLang->getWords(typeIndex);
	}


	Lang* getLangFromID(LangType langID) const {
		for (int i = 0 ; i < _nbLang ; ++i)
		{
			if ( _langList[i] && _langList[i]->_langID == langID )
				return _langList[i].get();
		}
		return nullptr;
	}

	Lang* getLangFromIndex(size_t i) const {
		return (i < static_cast<size_t>(_nbLang)) ? _langList[i].get() : nullptr;
	}

	int getNbLang() const { return _nbLang; }

	// Parameters.h:1468
	LangType getLangFromExt(const wchar_t *ext);

	// Parameters.h:1512
	const ScintillaViewParams& getSVP() const {	return _svp; }

	// Parameters.h:1529-1533
	LexerStylerArray& getLStylerArray() { return _lexerStylerVect; }
	StyleArray& getGlobalStylers() { return _widgetStyleArray; }

	StyleArray& getMiscStylerArray() { return _widgetStyleArray; }
	GlobalOverride& getGlobalOverrideStyle() { return _nppGUI._globalOverride; }

	// Parameters.h:1539
	bool isInFontList(const std::wstring& fontName2Search) const;

	// Parameters.h:1547
	int getExternalLangIndexFromName(const wchar_t *externalLangName) const;

	// Parameters.h:1680
	int langTypeToCommandID(LangType lt) const;

	// Parameters.h:2032, 2040
	void feedKeyWordsParameters(const NppXml::Element& element);
	bool feedStylerArray(const NppXml::Element& element);

	/// The host's answer to "is this face installed" (STYLE-FONT-1). Unset: every face is installed.
	std::function<bool(const std::wstring& fontName)> _isFontInstalled;

private:
	// Parameters.h:1821-1824
	NppGUI _nppGUI;
	ScintillaViewParams _svp;
	std::unique_ptr<Lang> _langList[NB_LANG] = { nullptr };
	int _nbLang = 0;

	// Parameters.h:1850-1851
	LexerStylerArray _lexerStylerVect;
	StyleArray _widgetStyleArray;
};
