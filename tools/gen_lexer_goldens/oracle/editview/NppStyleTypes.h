/* Notepad++ v8.9.9's language and style types, extracted for Tessera (ADR 0009).
 *
 * Copied as written from Parameters.h:
 *   - Style, GlobalOverride, StyleArray, LexerStyler, SortLexersInAlphabeticalOrder and
 *     LexerStylerArray (Parameters.h:334-493);
 *   - ScintillaViewParams (Parameters.h:903-969): every field at Notepad++'s default, which is what
 *     the lexer setup reads until config.xml is read (M7, STYLE-GLOBAL-2);
 *   - Lang (Parameters.h:971-1028).
 *
 * NppGUI (Parameters.h:718-900) is a Win32 preferences block; only the fields the extracted
 * functions read are declared, each with its upstream line and default. Nothing else differs.
 * Line ends are LF and trailing blanks are stripped (git diff --check).
 */

#pragma once

#include "windows.h"  // compat: COLORREF, RGB

#include "LangType.h"
#include "NppConstants.h"  // vendored byte-identical: STYLE_NOT_USED, COLORSTYLE_*, NB_LIST, folderStyle
#include "NppXml.h"        // vendored byte-identical
#include "colors.h"

#include <algorithm>
#include <cassert>
#include <cstring>
#include <cwchar>
#include <stdexcept>
#include <string>
#include <vector>

// Parameters.h:334-493
struct Style final
{
	int _styleID = STYLE_NOT_USED;
	std::wstring _styleDesc;

	COLORREF _fgColor = static_cast<COLORREF>(STYLE_NOT_USED);
	COLORREF _bgColor = static_cast<COLORREF>(STYLE_NOT_USED);
	int _colorStyle = COLORSTYLE_ALL;

	bool _isFontEnabled = false;
	std::wstring _fontName;
	int _fontStyle = STYLE_NOT_USED;
	int _fontSize = STYLE_NOT_USED;

	int _nesting = FONTSTYLE_NONE;

	int _keywordClass = STYLE_NOT_USED;
	std::string _keywords;
};


struct GlobalOverride final
{
	bool isEnable() const {return (enableFg || enableBg || enableFont || enableFontSize || enableBold || enableItalic || enableUnderLine);}
	bool enableFg = false;
	bool enableBg = false;
	bool enableFont = false;
	bool enableFontSize = false;
	bool enableBold = false;
	bool enableItalic = false;
	bool enableUnderLine = false;
};

struct StyleArray
{
	auto begin() const { return _styleVect.begin(); }
	auto end() const { return _styleVect.end(); }
	auto begin() { return _styleVect.begin(); }
	auto end() { return _styleVect.end(); }
	void clear() { _styleVect.clear(); }

	Style& getStyler(size_t index) {
		if (index >=  _styleVect.size())
			throw std::out_of_range("Styler index out of range");
		return _styleVect[index];
	}

	void addStyler(int styleID, const NppXml::Element& styleNode);

	void addStyler(int styleID, const std::wstring& styleName) {
		_styleVect.emplace_back();
		Style& s = _styleVect.back();
		s._styleID = styleID;
		s._styleDesc = styleName;
		s._fgColor = black;
		s._bgColor = white;
	}

	Style* findByID(int id) {
		auto it = std::find_if(_styleVect.begin(), _styleVect.end(),
			[&id](const Style& s) { return s._styleID == id; });

		return (it != _styleVect.end()) ? &(*it) : nullptr;
	}

	Style* findByName(const std::wstring& name) {
		auto it = std::find_if(_styleVect.begin(), _styleVect.end(),
			[&name](const Style& s) { return s._styleDesc == name; });

		return (it != _styleVect.end()) ? &(*it) : nullptr;
	}

protected:
	std::vector<Style> _styleVect;
};



struct LexerStyler : public StyleArray
{
public:
	LexerStyler() noexcept = default;
	LexerStyler(const LexerStyler& ls) noexcept = default;
	LexerStyler& operator=(const LexerStyler& ls)
	{
		if (this != &ls)
		{
			this->_styleVect = ls._styleVect;
			this->_lexerName = ls._lexerName;
			this->_lexerDesc = ls._lexerDesc;
			this->_lexerUserExt = ls._lexerUserExt;
		}
		return *this;
	}

	void setLexerName(const wchar_t *lexerName)
	{
		_lexerName = lexerName;
	}

	void setLexerDesc(const wchar_t *lexerDesc)
	{
		_lexerDesc = lexerDesc;
	}

	void setLexerUserExt(const wchar_t *lexerUserExt) {
		_lexerUserExt = lexerUserExt;
	}

	const wchar_t* getLexerName() const { return _lexerName.c_str(); }
	const wchar_t* getLexerDesc() const { return _lexerDesc.c_str(); }
	const wchar_t* getLexerUserExt() const { return _lexerUserExt.c_str(); }

private :
	std::wstring _lexerName;
	std::wstring _lexerDesc;
	std::wstring _lexerUserExt;
};

struct SortLexersInAlphabeticalOrder {
	bool operator() (const LexerStyler& l, const LexerStyler& r) const {
		if (std::wcscmp(l.getLexerDesc(), L"Search result") == 0)
			return false;
		if (std::wcscmp(r.getLexerDesc(), L"Search result") == 0)
			return true;
		return std::wcscmp(l.getLexerDesc(), r.getLexerDesc()) < 0;
	}
};

struct LexerStylerArray
{
	size_t getNbLexer() const { return _lexerStylerVect.size(); }
	void clear() { _lexerStylerVect.clear(); }

	LexerStyler & getLexerFromIndex(size_t index)
	{
		assert(index < _lexerStylerVect.size());
		return _lexerStylerVect[index];
	}

	const wchar_t * getLexerNameFromIndex(size_t index) const { return _lexerStylerVect[index].getLexerName(); }
	const wchar_t * getLexerDescFromIndex(size_t index) const { return _lexerStylerVect[index].getLexerDesc(); }

	LexerStyler* getLexerStylerByName(const wchar_t* lexerName) {
		if (!lexerName) return nullptr;
		auto it = std::find_if(_lexerStylerVect.begin(), _lexerStylerVect.end(),
			[&lexerName](const LexerStyler& ls) { return std::wcscmp(ls.getLexerName(), lexerName) == 0; });

		return (it != _lexerStylerVect.end()) ? &(*it) : nullptr;
	}

	void addLexerStyler(const char* lexerName, const char* lexerDesc, const char* lexerUserExt, const NppXml::Element& lexerNode);

	void sort() {
		std::sort(_lexerStylerVect.begin(), _lexerStylerVect.end(), SortLexersInAlphabeticalOrder());
	}

private :
	std::vector<LexerStyler> _lexerStylerVect;
};

// Parameters.h:903-969
struct ScintillaViewParams
{
	bool _lineNumberMarginShow = true;
	bool _lineNumberMarginDynamicWidth = true;
	bool _bookMarkMarginShow = true;

	bool _isChangeHistoryMarginEnabled = true;
	bool _isChangeHistoryIndicatorEnabled = false;
	changeHistoryState _isChangeHistoryEnabled4NextSession = changeHistoryState::margin; // no -> 0 (disable), yes -> 1 (margin), yes ->2 (indicator), yes-> 3 (margin + indicator)

	folderStyle _folderStyle = folderStyle::FOLDER_STYLE_BOX; //"simple", "arrow", "circle", "box" and "none"
	lineWrapMethod _lineWrapMethod = lineWrapMethod::LINEWRAP_ALIGNED;
	bool _foldMarginShow = true;
	bool _indentGuideLineShow = true;
	lineHiliteMode _currentLineHiliteMode = LINEHILITE_HILITE;
	unsigned char _currentLineFrameWidth = 1; // 1-6 pixel
	bool _wrapSymbolShow = false;
	bool _doWrap = false;
	bool _isEdgeBgMode = false;

	std::vector<size_t> _edgeMultiColumnPos;
	intptr_t _zoom = 0;
	intptr_t _zoom2 = 0;
	bool _zoomSync = false;
	bool _whiteSpaceShow = false;
	bool _eolShow = false;
	enum crlfMode {plainText = 0, roundedRectangleText = 1, plainTextCustomColor = 2, roundedRectangleTextCustomColor = 3};
	crlfMode _eolMode = roundedRectangleText;
	bool _npcShow = false;
	enum npcMode { identity = 0, abbreviation = 1, codepoint = 2 };
	npcMode _npcMode = abbreviation;
	bool _npcCustomColor = false;
	bool _npcIncludeCcUniEol = false;
	bool _ccUniEolShow = true;
	bool _npcNoInputC0 = true;

	int _borderWidth = 2;
	bool _virtualSpace = false;
	bool _scrollBeyondLastLine = true;
	bool _rightClickKeepsSelection = false;
	bool _selectedTextForegroundSingleColor = false;
	bool _disableAdvancedScrolling = false;
	bool _doSmoothFont = false;
	bool _showBorderEdge = true;

	unsigned char _paddingLeft = 0;  // 0-9 pixel
	unsigned char _paddingRight = 0; // 0-9 pixel

	// distractionFreeDivPart is used for dividing the fullscreen pixel width.
	// the result of division will be the left & right padding in Distraction Free mode
	unsigned char _distractionFreeDivPart = 4;     // 3-9 parts

	int getDistractionFreePadding(int editViewWidth) const {
		const int defaultDiviser = 4;
		int diviser = _distractionFreeDivPart > 2 ? _distractionFreeDivPart : defaultDiviser;
		int paddingLen = editViewWidth / diviser;
		if (paddingLen <= 0)
			paddingLen = editViewWidth / defaultDiviser;
		return paddingLen;
	}

	bool _lineCopyCutWithoutSelection = true;
	bool _disableSelectedTextDragDrop = false;

	bool _multiSelection = true;      // if _multiSelection is false
	bool _columnSel2MultiEdit = true; // _columnSel2MultiEdit must be false
};

// Parameters.h:971-1028
struct Lang final
{
	LangType _langID = L_TEXT;
	std::wstring _langName;
	std::wstring _defaultExtList;
	std::string _langKeyWordList[NB_LIST];
	std::string _pCommentLineSymbol;
	std::string _pCommentStart;
	std::string _pCommentEnd;

	int _tabSize = -1;
	bool _isTabReplacedBySpace = false;
	bool _isBackspaceUnindent = false;

	Lang() noexcept = default;

	Lang(LangType langID, const wchar_t* name, const wchar_t* extLst, const char* commentLine, const char* commentStart, const char* commentEnd, int tabInfo, bool isBackspaceUnindent) noexcept
		: _langID(langID), _langName(name), _defaultExtList(extLst)
		, _pCommentLineSymbol(commentLine), _pCommentStart(commentStart), _pCommentEnd(commentEnd)
		, _isBackspaceUnindent(isBackspaceUnindent)
	{
		setTabInfo(tabInfo);
	}

	~Lang() = default;

	void setTabInfo(int tabInfo)
	{
		static constexpr int MASK_ReplaceBySpc = 0x80;
		static constexpr int MASK_TabSize = 0x7F;
		if (tabInfo != -1 && tabInfo & MASK_TabSize)
		{
			_isTabReplacedBySpace = (tabInfo & MASK_ReplaceBySpc) != 0;
			_tabSize = tabInfo & MASK_TabSize;
		}
	}

	const wchar_t* getDefaultExtList() const {
		return _defaultExtList.c_str();
	}

	void setWords(const char* words, int index) {
		_langKeyWordList[index] = words;
	}

	const char* getWords(int index) const {
		return _langKeyWordList[index].c_str();
	}

	LangType getLangID() const { return _langID; }
	const wchar_t* getLangName() const { return _langName.c_str(); }

	int getTabInfo() const
	{
		if (_tabSize == -1) return -1;
		return (_isTabReplacedBySpace?0x80:0x00) | _tabSize;
	}
};

// upstream Parameters.h:718-900: NppGUI holds every Win32 preference; only the fields the extracted
// lexer setup reads are declared, at upstream's defaults. config.xml replaces them in M7.
struct NppGUI final
{
	int _tabSize = 4;                    // Parameters.h:738
	bool _tabReplacedBySpace = false;    // Parameters.h:739
	bool _backspaceUnindent = false;     // Parameters.h:740
	bool _backSlashIsEscapeCharacterForSql = true;  // Parameters.h:786
	GlobalOverride _globalOverride;      // Parameters.h:820
};
