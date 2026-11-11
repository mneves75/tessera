/* NppLanguageStyles: the extract's entry points for the bridge (ADR 0009). Tessera's code. */

#include "NppLanguageStyles.h"

#include "BufferLanguage.h"
#include "NppParameters.h"
#include "ScintillaEditView.h"

#include <pugixml.hpp>

namespace
{
	/// NppXml::loadFile's flags (NppXml.h:39-41), which upstream loads both files with
	/// (Parameters.cpp:1470, 1539), so the keyword text is the text upstream reads.
	constexpr unsigned int kNppXmlLoadFlags = pugi::parse_default | pugi::parse_comments | pugi::parse_declaration;

	/// 0xRRGGBB from a COLORREF (0x00BBGGRR), or -1 for STYLE_NOT_USED.
	long rgbFromColorRef(COLORREF color)
	{
		if (color == static_cast<COLORREF>(STYLE_NOT_USED))
			return -1;
		return static_cast<long>(((color & 0xFF) << 16) | (color & 0xFF00) | ((color >> 16) & 0xFF));
	}

	int tableIndex(const std::wstring& languageName)
	{
		for (int lang = L_TEXT; lang <= L_EXTERNAL; ++lang)
		{
			if (languageName == ScintillaEditView::_langNameInfoArray[lang]._langName)
				return lang;
		}
		return -1;
	}
}

NppLanguageStyles::NppLanguageStyles() : _params(std::make_unique<NppParameters>()) {}

NppLanguageStyles::~NppLanguageStyles() = default;

std::unique_ptr<NppLanguageStyles> NppLanguageStyles::load(
	const void* languagesBytes, size_t languagesLength,
	const void* stylesBytes, size_t stylesLength,
	std::function<bool(const std::wstring& fontName)> isFontInstalled,
	LoadResult* result, std::string* message)
{
	pugi::xml_document langsDoc;
	const pugi::xml_parse_result langsParse = langsDoc.load_buffer(languagesBytes, languagesLength, kNppXmlLoadFlags);
	if (!langsParse)
	{
		if (result) *result = LoadResult::malformedLanguages;
		if (message) *message = std::string(langsParse.description()) + " at offset " + std::to_string(langsParse.offset);
		return nullptr;
	}

	pugi::xml_document stylesDoc;
	const pugi::xml_parse_result stylesParse = stylesDoc.load_buffer(stylesBytes, stylesLength, kNppXmlLoadFlags);
	if (!stylesParse)
	{
		if (result) *result = LoadResult::malformedStyles;
		if (message) *message = std::string(stylesParse.description()) + " at offset " + std::to_string(stylesParse.offset);
		return nullptr;
	}

	std::unique_ptr<NppLanguageStyles> styles(new NppLanguageStyles());
	NppParameters& params = *styles->_params;
	params._isFontInstalled = std::move(isFontInstalled);

	NppParameters::Scope scope(params);

	// Parameters.cpp:2157-2163 (getLangKeywordsFromXmlTree), without updateFromModelXml: the pristine
	// model has nothing to merge (ADR 0009).
	NppXml::Element langsRoot = NppXml::firstChildElement(&langsDoc, "NotepadPlus");
	if (langsRoot)
		params.feedKeyWordsParameters(langsRoot);

	// Parameters.cpp:2183-2192 (getUserStylersFromXmlTree), without addDefaultStyles and
	// updateFromModelXml, which fill in a user's incomplete file (M4, ADR 0009).
	NppXml::Element stylesRoot = NppXml::firstChildElement(&stylesDoc, "NotepadPlus");
	if (stylesRoot)
		params.feedStylerArray(stylesRoot);

	if (result) *result = LoadResult::ok;
	return styles;
}

std::vector<std::wstring> NppLanguageStyles::languageNames() const
{
	std::lock_guard<std::recursive_mutex> guard(_lock);
	std::vector<std::wstring> names;
	for (int i = 0; i < _params->getNbLang(); ++i)
	{
		if (const Lang* lang = _params->getLangFromIndex(static_cast<size_t>(i)))
			names.emplace_back(lang->getLangName());
	}
	return names;
}

std::wstring NppLanguageStyles::languageNameForFile(const std::wstring& fileName, const unsigned char* bytes, size_t length)
{
	std::lock_guard<std::recursive_mutex> guard(_lock);
	NppParameters::Scope scope(*_params);
	LangType lang = BufferLanguage::langFromFileName(*_params, fileName);
	// Buffer.cpp:2274-2278: the content decides only while the name left plain text.
	if (lang == L_TEXT && bytes)
		lang = FileManager::detectLanguageFromTextBeginning(bytes, length);
	return ScintillaEditView::_langNameInfoArray[lang]._langName;
}

bool NppLanguageStyles::tableRow(const std::wstring& languageName, std::wstring* shortName, std::wstring* longName, std::string* lexerName)
{
	const int index = tableIndex(languageName);
	if (index < 0)
		return false;
	const LanguageNameInfo& row = ScintillaEditView::_langNameInfoArray[index];
	if (shortName) *shortName = row._shortName;
	if (longName) *longName = row._longName;
	if (lexerName) *lexerName = row._lexerID;
	return true;
}

NppLanguageStyles::DefaultStyle NppLanguageStyles::defaultStyle() const
{
	std::lock_guard<std::recursive_mutex> guard(_lock);
	DefaultStyle result;
	if (const Style* style = _params->getMiscStylerArray().findByID(STYLE_DEFAULT))
	{
		result.foregroundRGB = rgbFromColorRef(style->_fgColor);
		result.backgroundRGB = rgbFromColorRef(style->_bgColor);
		result.fontName = style->_fontName;
		result.fontSize = style->_fontSize > 0 ? style->_fontSize : -1;
	}
	return result;
}

void NppLanguageStyles::applyLanguage(ScintillaHost& host, const std::wstring& languageName)
{
	std::lock_guard<std::recursive_mutex> guard(_lock);
	NppParameters::Scope scope(*_params);
	ScintillaEditView view(host);
	view.defineDocType(NppParameters::getLangIDFromStr(languageName.c_str()));
}

void NppLanguageStyles::applyGlobalStyles(ScintillaHost& host)
{
	std::lock_guard<std::recursive_mutex> guard(_lock);
	NppParameters::Scope scope(*_params);
	ScintillaEditView view(host);
	view.performGlobalStyles();
}

void NppLanguageStyles::updateLineNumberWidth(ScintillaHost& host)
{
	std::lock_guard<std::recursive_mutex> guard(_lock);
	NppParameters::Scope scope(*_params);
	ScintillaEditView view(host);
	view.updateLineNumberWidth();
}
