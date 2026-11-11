/* Notepad++ v8.9.9's langs.xml and stylers.xml readers and its extension lookup, extracted for
 * Tessera (ADR 0009).
 *
 *   strVal, hexStrVal, getKwClassFromName ........ Parameters.cpp:658-700
 *   getBoolAttribute ............................. Parameters.cpp:716-730
 *   NppParameters::getLangFromExt ................ Parameters.cpp:4457-4481
 *   NppParameters::feedStylerArray ............... Parameters.cpp:5276-5323
 *   LexerStylerArray::addLexerStyler ............. Parameters.cpp:5437-5461
 *   StyleArray::addStyler ........................ Parameters.cpp:5463-5530
 *   NppParameters::getLangIDFromStr .............. Parameters.cpp:5765-5787
 *   NppParameters::feedKeyWordsParameters ........ Parameters.cpp:5982-6034
 *
 * The bodies are upstream's. Each change carries `// upstream Parameters.cpp:<line>: <what changed>`
 * immediately above it. The compat members (getInstance, Scope, isInFontList,
 * getExternalLangIndexFromName) are at the end of this file.
 */

#include "NppParameters.h"

#include "Common.h"  // compat: string2wstring, isInList
#include "ScintillaEditView.h"

#include <array>
#include <cstdlib>
#include <cstring>
#include <cwchar>

using namespace std;

// Parameters.cpp:658-700
static int strVal(const char* str, int base)
{
	if (!str) return -1;
	if (!str[0]) return 0;

	char* finStr;
	// upstream Parameters.cpp:664: `long` is 32 bits on Windows and 64 here, so strtol's overflow
	// answer is clamped to Windows' LONG_MAX/LONG_MIN before it narrows to int, as it does upstream.
	const int result = static_cast<int>(std::clamp<long>(std::strtol(str, &finStr, base), INT32_MIN, INT32_MAX));
	if (*finStr != '\0')
		return -1;
	return result;
}

static int hexStrVal(const char* str)
{
	return strVal(str, 16);
}

static int getKwClassFromName(const char* str)
{
	if(!str) return -1;
	if (std::strcmp(str, "instre1") == 0) return LANG_INDEX_INSTR;
	if (std::strcmp(str, "instre2") == 0) return LANG_INDEX_INSTR2;
	if (std::strcmp(str, "type1") == 0) return LANG_INDEX_TYPE;
	if (std::strcmp(str, "type2") == 0) return LANG_INDEX_TYPE2;
	if (std::strcmp(str, "type3") == 0) return LANG_INDEX_TYPE3;
	if (std::strcmp(str, "type4") == 0) return LANG_INDEX_TYPE4;
	if (std::strcmp(str, "type5") == 0) return LANG_INDEX_TYPE5;
	if (std::strcmp(str, "type6") == 0) return LANG_INDEX_TYPE6;
	if (std::strcmp(str, "type7") == 0) return LANG_INDEX_TYPE7;
	if (std::strcmp(str, "substyle1") == 0) return LANG_INDEX_SUBSTYLE1;
	if (std::strcmp(str, "substyle2") == 0) return LANG_INDEX_SUBSTYLE2;
	if (std::strcmp(str, "substyle3") == 0) return LANG_INDEX_SUBSTYLE3;
	if (std::strcmp(str, "substyle4") == 0) return LANG_INDEX_SUBSTYLE4;
	if (std::strcmp(str, "substyle5") == 0) return LANG_INDEX_SUBSTYLE5;
	if (std::strcmp(str, "substyle6") == 0) return LANG_INDEX_SUBSTYLE6;
	if (std::strcmp(str, "substyle7") == 0) return LANG_INDEX_SUBSTYLE7;
	if (std::strcmp(str, "substyle8") == 0) return LANG_INDEX_SUBSTYLE8;

	if ((str[1] == '\0') && (str[0] >= '0') && (str[0] <= '8')) // up to KEYWORDSET_MAX
		return str[0] - '0';

	return -1;
}

// Parameters.cpp:716-730
static constexpr std::array<const char*, 2> STR_BOOL_YESNO{ { "yes", "no" } };
static constexpr std::array<const char*, 2> STR_BOOL_SHOWHIDE{ { "show", "hide" } };

[[nodiscard]] static bool getBoolAttribute(const NppXml::Element& elem, const char* name, bool defaultVal = false, const std::array<const char*, 2>& strs2cmp = STR_BOOL_YESNO)
{
	const char* str = NppXml::attribute(elem, name);
	if (str)
	{
		if (std::strcmp(str, strs2cmp[0]) == 0)
			return true;
		if (std::strcmp(str, strs2cmp[1]) == 0)
			return false;
	}
	return defaultVal;
}

// Parameters.cpp:4457-4481
LangType NppParameters::getLangFromExt(const wchar_t *ext)
{
	// first check a user defined extensions for styles
	LexerStylerArray &lexStyleList = getLStylerArray();
	for (size_t i = 0 ; i < lexStyleList.getNbLexer(); ++i)
	{
		const LexerStyler& styler = lexStyleList.getLexerFromIndex(i);
		const wchar_t *extList = styler.getLexerUserExt();

		if (isInList(ext, extList))
			return getLangIDFromStr(styler.getLexerName());
	}

	// then check languages extensions
	int i = getNbLang() - 1;
	while (i >= 0)
	{
		const Lang* l = getLangFromIndex(i--);
		const wchar_t *defList = l->getDefaultExtList();

		if (defList[0] && isInList(ext, defList))
			return l->getLangID();
	}
	return L_TEXT;
}

// Parameters.cpp:5276-5323
bool NppParameters::feedStylerArray(const NppXml::Element& element)
{
	NppXml::Element styleRoot = NppXml::firstChildElement(element, "LexerStyles");
	if (!styleRoot) return false;

	// For each lexer
	for (NppXml::Element childNode = NppXml::firstChildElement(styleRoot, "LexerType");
		childNode;
		childNode = NppXml::nextSiblingElement(childNode, "LexerType") )
	{
		const char* lexerName = NppXml::attribute(childNode, "name");
		const char* lexerDesc = NppXml::attribute(childNode, "desc");
		const char* lexerUserExt = NppXml::attribute(childNode, "ext");
		if (lexerName)
		{
			_lexerStylerVect.addLexerStyler(lexerName, lexerDesc, lexerUserExt, childNode);
			// upstream Parameters.cpp:5292-5297: left out. An `excluded` external lexer goes to the
			// Language menu's hidden list (NppGUI::_excludedLangList); external lexers and that menu
			// are M4/M5, so getExternalLangIndexFromName would answer -1 and the branch never runs.
		}
	}

	_lexerStylerVect.sort();

	// The global styles for all lexers
	NppXml::Element globalStyleRoot = NppXml::firstChildElement(element, "GlobalStyles");
	if (!globalStyleRoot) return false;

	for (NppXml::Element childNode = NppXml::firstChildElement(globalStyleRoot, "WidgetStyle");
		childNode;
		childNode = NppXml::nextSiblingElement(childNode, "WidgetStyle") )
	{
		const char* name = NppXml::attribute(childNode, "name");
		if (name && _widgetStyleArray.findByName(string2wstring(name)))
			continue;

		const int styleID = NppXml::intAttribute(childNode, "styleID", -1);
		if (styleID != -1)
		{
			_widgetStyleArray.addStyler(styleID, childNode);
		}
	}

	return true;
}

// Parameters.cpp:5437-5530
void LexerStylerArray::addLexerStyler(const char* lexerName, const char* lexerDesc, const char* lexerUserExt, const NppXml::Element& lexerNode)
{
	_lexerStylerVect.emplace_back();
	LexerStyler& ls = _lexerStylerVect.back();

	if (lexerName)
		ls.setLexerName(string2wstring(lexerName).c_str());

	if (lexerDesc)
		ls.setLexerDesc(string2wstring(lexerDesc).c_str());

	if (lexerUserExt)
		ls.setLexerUserExt(string2wstring(lexerUserExt).c_str());

	for (NppXml::Element childNode = NppXml::firstChildElement(lexerNode, "WordsStyle");
		childNode;
		childNode = NppXml::nextSiblingElement(childNode, "WordsStyle"))
	{
		const int styleID = NppXml::intAttribute(childNode, "styleID", -1);
		if (styleID != -1)
		{
			ls.addStyler(styleID, childNode);
		}
	}
}

void StyleArray::addStyler(int styleID, const NppXml::Element& styleNode)
{
	bool isUser = styleID >> 16 == L_USER;
	if (isUser)
	{
		styleID = (styleID & 0xFFFF);
		if (styleID >= SCE_USER_STYLE_TOTAL_STYLES || findByID(styleID))
			return;
	}

	_styleVect.emplace_back();
	Style& s = _styleVect.back();
	s._styleID = styleID;

	if (styleNode)
	{
		// For _fgColor & _bgColor :
		// RGB() | (result & 0xFF000000): it's for the case of -1 (0xFFFFFFFF) returned by "hexStrVal(str)"
		const char* str = NppXml::attribute(styleNode, "name");
		if (str)
		{
			// upstream Parameters.cpp:5484-5487: a user-defined language's style takes its name from
			// globalMappper().styleNameMapper (UserDefineDialog). User-defined languages are M4 and no
			// caller here passes an L_USER id, so `isUser` is always false and the file's name is used.
			s._styleDesc = string2wstring(str);
		}

		str = NppXml::attribute(styleNode, "fgColor");
		if (str)
		{
			unsigned long result = hexStrVal(str);
			s._fgColor = (RGB((result >> 16) & 0xFF, (result >> 8) & 0xFF, result & 0xFF)) | (result & 0xFF000000);
		}

		str = NppXml::attribute(styleNode, "bgColor");
		if (str)
		{
			unsigned long result = hexStrVal(str);
			s._bgColor = (RGB((result >> 16) & 0xFF, (result >> 8) & 0xFF, result & 0xFF)) | (result & 0xFF000000);
		}

		s._colorStyle = NppXml::intAttribute(styleNode, "colorStyle", COLORSTYLE_ALL);

		str = NppXml::attribute(styleNode, "fontName");
		if (str)
		{
			s._fontName = string2wstring(str);
			s._isFontEnabled = true;
		}

		s._fontStyle = NppXml::intAttribute(styleNode, "fontStyle", STYLE_NOT_USED);
		s._fontSize = NppXml::intAttribute(styleNode, "fontSize", STYLE_NOT_USED);

		s._nesting = NppXml::intAttribute(styleNode, "nesting", static_cast<int>(FontStyle::FONTSTYLE_NONE));

		str = NppXml::attribute(styleNode, "keywordClass");
		if (str)
		{
			s._keywordClass = getKwClassFromName(str);
		}

		NppXml::Node v = NppXml::firstChild(styleNode);
		if (v)
		{
			s._keywords = NppXml::getValue(v);
		}
	}
}

// Parameters.cpp:5764-5787
// 2 restes : L_H, L_USER
LangType NppParameters::getLangIDFromStr(const wchar_t *langName)
{
	int lang = static_cast<int>(L_TEXT);
	for (; lang < static_cast<int>(L_EXTERNAL); ++lang)
	{
		const wchar_t* name = ScintillaEditView::_langNameInfoArray[lang]._langName;
		if (std::wcscmp(name, langName) == 0) //found lang?
		{
			return static_cast<LangType>(lang);
		}
	}

	//Cannot find language, check if its an external one

	auto l = static_cast<LangType>(lang);
	if (l == L_EXTERNAL) //try find external lexer
	{
		int id = NppParameters::getInstance().getExternalLangIndexFromName(langName);
		if (id != -1) return static_cast<LangType>(id + static_cast<int>(L_EXTERNAL));
	}

	return L_TEXT;
}

// Parameters.cpp:5982-6034
void NppParameters::feedKeyWordsParameters(const NppXml::Element& element)
{
	NppXml::Element langRoot = NppXml::firstChildElement(element, "Languages");
	if (!langRoot)
		return;

	for (NppXml::Element langNode = NppXml::firstChildElement(langRoot, "Language");
		langNode;
		langNode = NppXml::nextSiblingElement(langNode, "Language"))
	{
		if (_nbLang < NB_LANG)
		{
			const char* name = NppXml::attribute(langNode, "name");
			if (name)
			{
				const std::wstring wsName = string2wstring(name);
				const std::wstring wsExt = string2wstring(NppXml::attribute(langNode, "ext", ""));

				const int tabSettings = NppXml::intAttribute(langNode, "tabSettings", -1);
				const bool isBackspaceUnindent = getBoolAttribute(langNode, "backspaceUnindent");

				_langList[_nbLang] = std::make_unique<Lang>(
					getLangIDFromStr(wsName.c_str()),
					wsName.c_str(),
					wsExt.c_str(),
					NppXml::attribute(langNode, "commentLine", ""),
					NppXml::attribute(langNode, "commentStart", ""),
					NppXml::attribute(langNode, "commentEnd", ""),
					tabSettings,
					isBackspaceUnindent);

				for (NppXml::Element kwNode = NppXml::firstChildElement(langNode, "Keywords");
					kwNode;
					kwNode = NppXml::nextSiblingElement(kwNode, "Keywords"))
				{
					const char* indexName = NppXml::attribute(kwNode, "name");
					NppXml::Node kwVal = NppXml::firstChild(kwNode);
					std::string keyWords;
					if (indexName && kwVal)
						keyWords = NppXml::getValue(kwVal);

					const int i = getKwClassFromName(indexName);

					if (!keyWords.empty() && i >= 0 && i <= KEYWORDSET_MAX)
					{
						_langList[_nbLang]->setWords(keyWords.c_str(), i);
					}
				}
				++_nbLang;
			}
		}
	}
}

// MARK: - Compat members

namespace
{
	// The instance getInstance() answers on this thread (see NppParameters::Scope).
	thread_local NppParameters* t_currentParameters = nullptr;
}

// upstream Parameters.h:1417-1419: getInstance() returned the process singleton. Here it returns the
// instance a Scope made current on this thread, so every extracted body, static ones included
// (concatToBuildKeywordList, getFoldColor, getLangIDFromStr), reads the styles file being applied.
NppParameters& NppParameters::getInstance()
{
	assert(t_currentParameters != nullptr && "NppParameters used without a Scope");
	return *t_currentParameters;
}

NppParameters::Scope::Scope(NppParameters& params) noexcept : _previous(t_currentParameters)
{
	t_currentParameters = &params;
}

NppParameters::Scope::~Scope()
{
	t_currentParameters = _previous;
}

// upstream Parameters.cpp:2144-2155: the face list upstream enumerates from Win32
// (EnumFontFamiliesEx into _fontlist) becomes the host's answer. One macOS adaptation (ADR 0009,
// STYLE-FONT-1): Courier New, the models' default face, counts as not installed, so setSpecialStyle
// sends DEFAULT_FONT_NAME (Menlo here) in its place. The name in the file is never changed.
bool NppParameters::isInFontList(const std::wstring& fontName2Search) const
{
	if (fontName2Search.empty())
		return false;

	if (fontName2Search == L"Courier New")
		return false;

	return _isFontInstalled ? _isFontInstalled(fontName2Search) : true;
}

// upstream Parameters.cpp:2058-2066: the loop runs over the external lexers loaded from plugins.
// External lexers are M4, so none is loaded (_nbExternalLang is 0) and the answer is always -1.
int NppParameters::getExternalLangIndexFromName(const wchar_t* /*externalLangName*/) const
{
	return -1;
}
