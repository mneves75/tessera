/* The compat ScintillaEditView (ADR 0009, ADR 0008).
 *
 * Upstream's ScintillaEditView (ScintillaComponent/ScintillaEditView.h:242-1157) is a Win32 window
 * that owns a Scintilla control. Tessera keeps one compat class holding only the members its extracts
 * need: here the lexer and style setup; the search extract (ADR 0008, M3a) adds its own members.
 *
 * Its `execute` sends each Scintilla message to the host through `ScintillaHost` (the bridge adapts
 * the Objective-C messaging protocol in NppCore.h to it), so NppCore never links NppEngine. Lexer
 * creation is a host call too, because Lexilla's CreateLexer lives in the engine.
 *
 * Declarations and inline bodies below are upstream's, copied with the line ranges named above each
 * block; each change carries `// upstream ScintillaEditView.h:<line>: <what changed>`.
 * Line ends are LF and trailing blanks are stripped (git diff --check); no other whitespace differs.
 */

#pragma once

#include "windows.h"  // compat: WPARAM, LPARAM, LRESULT, COLORREF

#include "NppParameters.h"
#include "ScintillaHost.h"

#include <SciLexer.h>      // Lexilla's public header, read from the engine target (headers only)
#include <Sci_Position.h>
#include <Scintilla.h>

#include <cstdint>
#include <string>

// ScintillaEditView.h:70-82
//wordList
#define LIST_NONE 0
#define LIST_0 1
#define LIST_1 2
#define LIST_2 4
#define LIST_3 8
#define LIST_4 16
#define LIST_5 32
#define LIST_6 64
#define LIST_7 128
#define LIST_8 256

inline constexpr int NB_FOLDER_STATE = 7;

// ScintillaEditView.h:231-239
struct LanguageNameInfo {
	const wchar_t* _langName = nullptr;
	const wchar_t* _shortName = nullptr;
	const wchar_t* _longName = nullptr;
	LangType _langID = L_TEXT;
	const char* _lexerID = nullptr;
};

#define URL_INDIC 8

// upstream ScintillaEditView.h:242: the class no longer derives from Window, the Win32 HWND wrapper;
// the host stands in for the window (see the constructor).
class ScintillaEditView
{
public:
	// upstream ScintillaEditView.h:246-253: the view is built around a host instead of a Win32 window.
	explicit ScintillaEditView(ScintillaHost& host) noexcept : _host(&host) {}

	// upstream ScintillaEditView.h:275-283: _pScintillaFunc(_pScintillaPtr, ...) becomes the host's
	// message call; the exception guard and the -1 answer are upstream's.
	LRESULT execute(UINT Msg, WPARAM wParam=0, LPARAM lParam=0) const {
		try {
			return (_host) ? _host->message(Msg, wParam, lParam) : -1;
		}
		catch (...)
		{
			return -1;
		}
	}

	// ScintillaEditView.h:376-379
    static const int _SC_MARGE_LINENUMBER;
    static const int _SC_MARGE_SYMBOL;
    static const int _SC_MARGE_FOLDER;
    static const int _SC_MARGE_CHANGEHISTORY;

	// ScintillaEditView.h:381 (382, showChangeHistoryMargin, is not used by the extracted functions)
    void showMargin(int whichMarge, bool willBeShown = true);

	// ScintillaEditView.h:470-473
	static bool isShownCcUniEol() {
		const auto& svp = NppParameters::getInstance().getSVP();
		return svp._ccUniEolShow;
	}

	// ScintillaEditView.h:563-580
	void updateLineNumbersMargin(bool forcedToHide) {
		const ScintillaViewParams& svp = NppParameters::getInstance().getSVP();
		if (forcedToHide)
		{
			execute(SCI_SETMARGINWIDTHN, _SC_MARGE_LINENUMBER, 0);
		}
		else if (svp._lineNumberMarginShow)
		{
			updateLineNumberWidth();
		}
		else
		{
			execute(SCI_SETMARGINWIDTHN, _SC_MARGE_LINENUMBER, 0);
		}
	}

	void updateLineNumberWidth();
	void performGlobalStyles();

	// ScintillaEditView.h:645
	static LanguageNameInfo _langNameInfoArray[L_EXTERNAL+1];

	// ScintillaEditView.h:662-677
	static bool isPythonStyleIndentation(LangType typeDoc) {
		return (typeDoc == L_PYTHON || typeDoc == L_COFFEESCRIPT || typeDoc == L_HASKELL ||
			typeDoc == L_C || typeDoc == L_CPP || typeDoc == L_OBJC || typeDoc == L_CS || typeDoc == L_JAVA ||
			typeDoc == L_PHP || typeDoc == L_JS_EMBEDDED || typeDoc == L_JAVASCRIPT || typeDoc == L_MAKEFILE ||
			typeDoc == L_ASN1 || typeDoc == L_GDSCRIPT);
	}

	void defineDocType(LangType typeDoc);	//setup stylers for active document

	// upstream ScintillaEditView.h:671-673: the word-character functions are not part of this extract
	// (Preferences > Delimiter, M7).
	void setCRLF(long color = -1) const;
	void setNpcAndCcUniEOL(long color = -1) const;

	void setTabSettings(Lang* lang);
	// upstream ScintillaEditView.h:681-684: isCJK() is left out with the code-page switch it guards
	// (ScintillaEditView.cpp:1816-1827): every document is UTF-8 (ADR 0006).

	// ScintillaEditView.h:696
	void setElementColour(int element, COLORREF color) const { execute(SCI_SETELEMENTCOLOUR, element, color | 0xFF000000); }

// ScintillaEditView.h:698 (699-704, the Win32 subclassing and UDL statics, are not used)
protected:
	// upstream ScintillaEditView.h:709-711: the Scintilla function pointer pair becomes the host.
	ScintillaHost* _host = nullptr;

	// ScintillaEditView.h:705
    static const int _markersArray[][NB_FOLDER_STATE];

// ScintillaEditView.h:728-748
//Lexers and Styling
	// upstream ScintillaEditView.h:729: restyleBuffer (ScintillaEditView.cpp:2313) touches the Buffer;
	// re-lexing after an apply is the host's (T2).
	static const char* concatToBuildKeywordList(std::string& kwl, LangType langType, int keywordIndex);
	void setKeywords(LangType langType, const char* keywords, int index) const;
	void populateSubStyleKeywords(LangType langType, int baseStyleID, int numSubStyles, int firstLangIndex, const char** pKwArray) const;
	void setLexer(LangType langType, int whichList, int baseStyleID = STYLE_NOT_USED, int numSubStyles = 8) const;
	bool setLexerFromLangID(int langID) const;
	void makeStyle(LangType langType, const char** keywordArray = nullptr) const;
	void setStyle(Style styleToSet) const; //NOT by reference (style edited)
	void setSpecialStyle(const Style& styleToSet) const; //by reference
	void setSpecialIndicator(const Style& styleToSet) const {
		execute(SCI_INDICSETFORE, styleToSet._styleID, styleToSet._bgColor);
	}

	//Complex lexers (same lexer, different language)
	void setXmlLexer(LangType type) const;
	void setCppLexer(LangType langType) const;
	void setHTMLLexer() const;
	void setJsLexer() const;
	void setTclLexer() const;
	void setObjCLexer(LangType langType) const;
	// upstream ScintillaEditView.h:749-750: setUserLexer and setExternalLexer are left out
	// (ScintillaEditView.cpp:1096-1240): user-defined languages and external lexers are M4.
// ScintillaEditView.h:751-1106
	void setEmbeddedJSLexer() const;
	void setEmbeddedPhpLexer() const;
	void setEmbeddedAspLexer() const;
	void setJsonLexer(bool isJson5 = false) const;
	void setTypeScriptLexer() const;

	//Simple lexers
	void setCssLexer() {
		setLexer(L_CSS, LIST_0 | LIST_1 | LIST_4 | LIST_6);
	}

	void setLuaLexer() {
		setLexer(L_LUA, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6 | LIST_7, SCE_LUA_IDENTIFIER, 4);
	}

	void setMakefileLexer() {
		setLexer(L_MAKEFILE, LIST_NONE);
	}

	void setPropsLexer(bool isPropsButNotIni = true) {
		LangType L_id = isPropsButNotIni ? L_PROPS : L_INI;
		setLexer(L_id, LIST_NONE);
		execute(SCI_STYLESETEOLFILLED, SCE_PROPS_SECTION, true);
	}

	void setSqlLexer() {
		const bool kbBackSlash = NppParameters::getInstance().getNppGUI()._backSlashIsEscapeCharacterForSql;
		setLexer(L_SQL, LIST_0 | LIST_1 | LIST_4);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("sql.backslash.escapes"), reinterpret_cast<LPARAM>(kbBackSlash ? "1" : "0"));
	}

	void setMSSqlLexer() {
		setLexer(L_MSSQL, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
	}

	void setBashLexer() const {
		setLexerFromLangID(L_BASH);

		const char* pKwArray[NB_LIST]{};
		makeStyle(L_BASH, pKwArray);

		setKeywords(L_BASH, pKwArray[LANG_INDEX_INSTR], LANG_INDEX_INSTR);

		populateSubStyleKeywords(L_BASH, SCE_SH_IDENTIFIER, 4, LANG_INDEX_SUBSTYLE1, pKwArray);
		populateSubStyleKeywords(L_BASH, SCE_SH_SCALAR, 4, LANG_INDEX_SUBSTYLE5, pKwArray);

		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.compact"), reinterpret_cast<LPARAM>("0"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.comment"), reinterpret_cast<LPARAM>("1"));
	}

	void setVBLexer() {
		setLexer(L_VB, LIST_0);
	}

	void setPascalLexer() {
		setLexer(L_PASCAL, LIST_0);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.preprocessor"), reinterpret_cast<LPARAM>("1"));
	}

	void setPerlLexer() {
		setLexer(L_PERL, LIST_0);
	}

	void setPythonLexer() {
		setLexer(L_PYTHON, LIST_0 | LIST_1, SCE_P_IDENTIFIER);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.quotes.python"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.python.decorator.attributes"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.python.identifier.attributes"), reinterpret_cast<LPARAM>("1"));
	}

	void setGDScriptLexer() {
		setLexer(L_GDSCRIPT, LIST_0 | LIST_1, SCE_GD_IDENTIFIER);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.gdscript.keywords2.no.sub.identifiers"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.gdscript.whinge.level"), reinterpret_cast<LPARAM>("1"));
	}

	void setBatchLexer() {
		setLexer(L_BATCH, LIST_0);
	}

	void setTeXLexer() {
		for (int i = 0 ; i < 4 ; ++i)
			execute(SCI_SETKEYWORDS, i, reinterpret_cast<LPARAM>(""));
		setLexer(L_TEX, LIST_NONE);
	}

	void setNsisLexer() {
		setLexer(L_NSIS, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setFortranLexer() {
		setLexer(L_FORTRAN, LIST_0 | LIST_1 | LIST_2);
	}

	void setFortran77Lexer() {
		setLexer(L_FORTRAN_77, LIST_0 | LIST_1 | LIST_2);
	}

	void setLispLexer(){
		setLexer(L_LISP, LIST_0 | LIST_1);
	}

	void setSchemeLexer(){
		setLexer(L_SCHEME, LIST_0 | LIST_1);
	}

	void setAsmLexer(){
		setLexer(L_ASM, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6 | LIST_7);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.asm.syntax.based"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.asm.comment.multiline"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.asm.comment.explicit"), reinterpret_cast<LPARAM>("1"));
	}

	void setDiffLexer(){
		setLexer(L_DIFF, LIST_NONE);
	}

	void setPostscriptLexer(){
		setLexer(L_PS, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setRubyLexer(){
		setLexer(L_RUBY, LIST_0);
		execute(SCI_STYLESETEOLFILLED, SCE_RB_POD, true);
	}

	void setSmalltalkLexer(){
		setLexer(L_SMALLTALK, LIST_0);
	}

	void setVhdlLexer(){
		setLexer(L_VHDL, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6);
	}

	void setKixLexer(){
		setLexer(L_KIX, LIST_0 | LIST_1 | LIST_2);
	}

	void setAutoItLexer(){
		setLexer(L_AU3, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.preprocessor"), reinterpret_cast<LPARAM>("1"));
	}

	void setCamlLexer(){
		setLexer(L_CAML, LIST_0 | LIST_1 | LIST_2);
	}

	void setAdaLexer(){
		setLexer(L_ADA, LIST_0);
	}

	void setVerilogLexer(){
		setLexer(L_VERILOG, LIST_0 | LIST_1);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.preprocessor"), reinterpret_cast<LPARAM>("1"));
	}

	void setMatlabLexer(){
		setLexer(L_MATLAB, LIST_0);
	}

	void setHaskellLexer(){
		setLexer(L_HASKELL, LIST_0);
	}

	void setInnoLexer() {
		setLexer(L_INNO, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
	}

	void setCmakeLexer() {
		setLexer(L_CMAKE, LIST_0 | LIST_1 | LIST_2);
	}

	void setYamlLexer() {
		setLexer(L_YAML, LIST_0);
	}

	//--------------------

	void setCobolLexer() {
		setLexer(L_COBOL, LIST_0 | LIST_1 | LIST_2);
	}
	void setGui4CliLexer() {
		setLexer(L_GUI4CLI, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4);
	}
	void setDLexer() {
		setLexer(L_D, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6);
	}
	void setPowerShellLexer() {
		setLexer(L_POWERSHELL, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
	}
	void setRLexer() {
		setLexer(L_R, LIST_0 | LIST_1 | LIST_2);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.r.escape.sequence"), reinterpret_cast<LPARAM>("1"));
	}

	void setCoffeeScriptLexer() {
		setLexer(L_COFFEESCRIPT, LIST_0 | LIST_1 | LIST_2  | LIST_3);
	}

	void setBaanCLexer() {
		setLexer(L_BAANC, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6 | LIST_7 | LIST_8);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.baan.styling.within.preprocessor"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$:"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.preprocessor"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.baan.syntax.based"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.baan.keywords.based"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.baan.sections"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.baan.inner.level"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_STYLESETEOLFILLED, SCE_BAAN_STRINGEOL, true);
	}

	void setSrecLexer() {
		setLexer(L_SREC, LIST_NONE);
	}

	void setIHexLexer() {
		setLexer(L_IHEX, LIST_NONE);
	}

	void setTEHexLexer() {
		setLexer(L_TEHEX, LIST_NONE);
	}

	void setAsn1Lexer() {
		setLexer(L_ASN1, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setAVSLexer() {
		setLexer(L_AVS, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_#"));
	}

	void setBlitzBasicLexer() {
		setLexer(L_BLITZBASIC, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setPureBasicLexer() {
		setLexer(L_PUREBASIC, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setFreeBasicLexer() {
		setLexer(L_FREEBASIC, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setCsoundLexer() {
		setLexer(L_CSOUND, LIST_0 | LIST_1 | LIST_2);
		execute(SCI_STYLESETEOLFILLED, SCE_CSOUND_STRINGEOL, true);
	}

	void setErlangLexer() {
		setLexer(L_ERLANG, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
	}

	void setESCRIPTLexer() {
		setLexer(L_ESCRIPT, LIST_0 | LIST_1 | LIST_2);
	}

	void setForthLexer() {
		setLexer(L_FORTH, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789%-"));
	}

	void setLatexLexer() {
		setLexer(L_LATEX, LIST_NONE);
	}

	void setMMIXALLexer() {
		setLexer(L_MMIXAL, LIST_0 | LIST_1 | LIST_2);
	}

	void setNimrodLexer() {
		setLexer(L_NIM, LIST_0);
	}

	void setNncrontabLexer() {
		setLexer(L_NNCRONTAB, LIST_0 | LIST_1 | LIST_2);
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789%-"));
	}

	void setOScriptLexer() {
		setLexer(L_OSCRIPT, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$"));
	}

	void setREBOLLexer() {
		setLexer(L_REBOL, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6);
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789?!.'+-*&|=_~"));
	}

	void setRegistryLexer() {
		setLexer(L_REGISTRY, LIST_NONE);
	}

	void setRustLexer() {
		setLexer(L_RUST, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6);
		execute(SCI_SETWORDCHARS, 0, reinterpret_cast<LPARAM>("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_#"));
	}

	void setSpiceLexer() {
		setLexer(L_SPICE, LIST_0 | LIST_1 | LIST_2);
	}

	void setTxt2tagsLexer() {
		setLexer(L_TXT2TAGS, LIST_NONE);
	}

	void setVisualPrologLexer() {
		setLexer(L_VISUALPROLOG, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setHollywoodLexer() {
		setLexer(L_HOLLYWOOD, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setRakuLexer(){
		setLexer(L_RAKU, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5 | LIST_6);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.raku.comment.multiline"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.raku.comment.pod"), reinterpret_cast<LPARAM>("1"));
	}

	void setTomlLexer(){
		setLexer(L_TOML, LIST_0);
	}

	void setSasLexer(){
		setLexer(L_SAS, LIST_0 | LIST_1 | LIST_2 | LIST_3);
	}

	void setSTTXTLexer() {
		setLexer(L_STTXT, LIST_0 | LIST_1 | LIST_2 | LIST_3 | LIST_4 | LIST_5);
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.compact"), reinterpret_cast<LPARAM>("0"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.comment"), reinterpret_cast<LPARAM>("1"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("fold.preprocessor"), reinterpret_cast<LPARAM>("1"));
	}

	void setErrorListLexer() {
		setLexer(L_ERRORLIST, LIST_NONE);
		bool doShowEscapeChars = isShownCcUniEol();	// decide based on the ControlCharacter+UnicodeEOL flag
		execute(SCI_STYLESETVISIBLE, static_cast<WPARAM>(SCE_ERR_ESCSEQ), static_cast<LPARAM>(doShowEscapeChars));
		execute(SCI_STYLESETVISIBLE, static_cast<WPARAM>(SCE_ERR_ESCSEQ_UNKNOWN), static_cast<LPARAM>(doShowEscapeChars));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.errorlist.value.separate"), reinterpret_cast<LPARAM>("0"));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.errorlist.escape.sequences"), reinterpret_cast<LPARAM>("1"));
	}

	void setEscSeqLexer() {
		setLexer(L_ESCSEQ, LIST_NONE);
		bool doShowEscapeChars = isShownCcUniEol();	// decide based on the ControlCharacter+UnicodeEOL flag
		execute(SCI_STYLESETVISIBLE, static_cast<WPARAM>(SCE_ESCSEQ_IDENTIFIER), static_cast<LPARAM>(doShowEscapeChars));
		execute(SCI_STYLESETVISIBLE, static_cast<WPARAM>(SCE_ESCSEQ_UNKNOWN), static_cast<LPARAM>(doShowEscapeChars));
		execute(SCI_SETPROPERTY, reinterpret_cast<WPARAM>("lexer.escseq.colour.text"), reinterpret_cast<LPARAM>("1"));
	}

	//--------------------

	// upstream ScintillaEditView.h:1107-1116: setSearchResultLexer is left out; the search-result
	// view arrives with Find in Files (M3b).

// ScintillaEditView.h:1118-1141
	static bool isNeededFolderMargin(LangType typeDoc) {
		switch (typeDoc)
		{
			case L_ASCII:
			case L_BATCH:
			case L_TEXT:
			case L_MAKEFILE:
			case L_HASKELL:
			case L_SMALLTALK:
			case L_KIX:
			case L_ADA:
				return false;
			default:
				return true;
		}
	}
//END: Lexers and Styling

	void defineMarker(int marker, int markerType, COLORREF fore, COLORREF back, COLORREF foreActive) {
		execute(SCI_MARKERDEFINE, marker, markerType);
		execute(SCI_MARKERSETFORE, marker, fore);
		execute(SCI_MARKERSETBACK, marker, back);
		execute(SCI_MARKERSETBACKSELECTED, marker, foreActive);
	}

// ScintillaEditView.h:1156-1157
	static void getFoldColor(COLORREF& fgColor, COLORREF& bgColor, COLORREF& activeFgColor);
};
