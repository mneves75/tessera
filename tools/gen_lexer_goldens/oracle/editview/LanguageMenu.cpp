/* Notepad++ v8.9.9's Language menu as session.xml uses it, extracted for Tessera (M4a T3).
 *
 *   Notepad_plus::menuID2LangType ........ Notepad_plus.cpp:4153-4357
 *   Notepad_plus::getLangFromMenuName .... Notepad_plus.cpp:7360-7385
 *   Notepad_plus::getLangFromMenu ........ Notepad_plus.cpp:7387-7404
 *
 * The bodies are upstream's. Each change carries `// upstream Notepad_plus.cpp:<line>: <what changed>`
 * immediately above it. Upstream asks Win32 for the text of a menu item; the two calls it makes are
 * answered at the top of this file from the English menu generated from Notepad_plus.rc.
 */

#include "LanguageMenu.h"

#include "LanguageMenuStrings.h"  // generated: the English Language menu, with menuCmdID.h
#include "NppParameters.h"

#include <cwchar>

using namespace std;

namespace
{
	// WinControls/shortcut/shortcut.h:26
	constexpr int menuItemStrLenMax = 64 + 64;

	// upstream Notepad_plus.cpp:7366, 7376, 7397: `_mainMenuHandle` is the main window's menu, whose
	// item text a translation (nativeLang.xml) may have replaced. Tessera has no translation until M7,
	// so the menu is always the English one Notepad_plus.rc defines.
	constexpr int _mainMenuHandle = 0;
	constexpr unsigned int MF_BYCOMMAND = 0x00000000L;  // WinUser.h

	// upstream Notepad_plus.cpp:7366, 7376, 7397: Win32's GetMenuStringW with MF_BYCOMMAND copies at
	// most `maxCount - 1` characters of the item's text and a terminating NUL, and answers the number
	// copied, or 0 when no item has that command. The items are the generated table's.
	int GetMenuString(int /*menu*/, int commandID, wchar_t* text, int maxCount, unsigned int /*flags*/)
	{
		for (const LanguageMenuItem& item : languageMenuItems)
		{
			if (item.commandID != commandID)
				continue;
			int length = 0;
			for (; item.text[length] != L'\0' && length < maxCount - 1; ++length)
				text[length] = item.text[length];
			text[length] = L'\0';
			return length;
		}
		if (maxCount > 0)
			text[0] = L'\0';
		return 0;
	}

	// upstream Notepad_plus.cpp:7367, 7377: lstrcmpW compares with the user's locale, which can rank
	// two different strings as equal; an exact comparison is used instead, so only the menu's own text
	// names an item (the menu texts are ASCII, where both agree).
	int lstrcmp(const wchar_t* a, const wchar_t* b)
	{
		return std::wcscmp(a, b);
	}
}

// Notepad_plus.cpp:4153-4357
// upstream Notepad_plus.cpp:4153: a static member of LanguageMenu instead of a member of Notepad_plus.
LangType LanguageMenu::menuID2LangType(int cmdID)
{
	switch (cmdID)
	{
        case IDM_LANG_C	:
            return L_C;
        case IDM_LANG_CPP :
            return L_CPP;
        case IDM_LANG_JAVA :
            return L_JAVA;
        case IDM_LANG_CS :
            return L_CS;
        case IDM_LANG_HTML :
            return L_HTML;
        case IDM_LANG_XML :
            return L_XML;
        case IDM_LANG_JS :
			return L_JAVASCRIPT;
		case IDM_LANG_JSON:
			return L_JSON;
		case IDM_LANG_JSON5:
			return L_JSON5;
        case IDM_LANG_PHP :
            return L_PHP;
        case IDM_LANG_ASP :
            return L_ASP;
        case IDM_LANG_JSP :
            return L_JSP;
        case IDM_LANG_CSS :
            return L_CSS;
        case IDM_LANG_LUA :
            return L_LUA;
        case IDM_LANG_PERL :
            return L_PERL;
        case IDM_LANG_PYTHON :
            return L_PYTHON;
        case IDM_LANG_PASCAL :
            return L_PASCAL;
        case IDM_LANG_BATCH :
            return L_BATCH;
        case IDM_LANG_OBJC :
            return L_OBJC;
        case IDM_LANG_VB :
            return L_VB;
        case IDM_LANG_SQL :
            return L_SQL;
        case IDM_LANG_MSSQL :
            return L_MSSQL;
        case IDM_LANG_ASCII :
            return L_ASCII;
        case IDM_LANG_TEXT :
            return L_TEXT;
        case IDM_LANG_RC :
            return L_RC;
        case IDM_LANG_MAKEFILE :
            return L_MAKEFILE;
        case IDM_LANG_INI :
            return L_INI;
        case IDM_LANG_TEX :
            return L_TEX;
        case IDM_LANG_FORTRAN :
            return L_FORTRAN;
		case IDM_LANG_FORTRAN_77 :
			return L_FORTRAN_77;
        case IDM_LANG_BASH :
            return L_BASH;
        case IDM_LANG_FLASH :
            return L_FLASH;
		case IDM_LANG_NSIS :
            return L_NSIS;
		case IDM_LANG_TCL :
            return L_TCL;
		case IDM_LANG_LISP :
			return L_LISP;
		case IDM_LANG_SCHEME :
			return L_SCHEME;
		case IDM_LANG_ASM :
            return L_ASM;
		case IDM_LANG_DIFF :
            return L_DIFF;
		case IDM_LANG_PROPS :
            return L_PROPS;
		case IDM_LANG_PS:
            return L_PS;
		case IDM_LANG_RUBY:
            return L_RUBY;
		case IDM_LANG_SMALLTALK:
            return L_SMALLTALK;
		case IDM_LANG_VHDL :
            return L_VHDL;
        case IDM_LANG_KIX :
            return L_KIX;
        case IDM_LANG_CAML :
            return L_CAML;
        case IDM_LANG_ADA :
            return L_ADA;
        case IDM_LANG_VERILOG :
            return L_VERILOG;
		case IDM_LANG_MATLAB :
            return L_MATLAB;
		case IDM_LANG_HASKELL :
            return L_HASKELL;
        case IDM_LANG_AU3 :
            return L_AU3;
		case IDM_LANG_INNO :
            return L_INNO;
		case IDM_LANG_CMAKE :
            return L_CMAKE;
		case IDM_LANG_YAML :
			return L_YAML;
        case IDM_LANG_COBOL :
            return L_COBOL;
        case IDM_LANG_D :
            return L_D;
        case IDM_LANG_GUI4CLI :
            return L_GUI4CLI;
        case IDM_LANG_POWERSHELL :
            return L_POWERSHELL;
        case IDM_LANG_R :
            return L_R;
		case IDM_LANG_COFFEESCRIPT :
            return L_COFFEESCRIPT;
		case IDM_LANG_BAANC:
			return L_BAANC;
		case IDM_LANG_SREC :
            return L_SREC;
		case IDM_LANG_IHEX :
            return L_IHEX;
		case IDM_LANG_TEHEX :
            return L_TEHEX;
		case IDM_LANG_SWIFT:
			return L_SWIFT;
        case IDM_LANG_ASN1 :
            return L_ASN1;
        case IDM_LANG_AVS :
            return L_AVS;
        case IDM_LANG_BLITZBASIC :
            return L_BLITZBASIC;
        case IDM_LANG_PUREBASIC :
            return L_PUREBASIC;
        case IDM_LANG_FREEBASIC :
            return L_FREEBASIC;
        case IDM_LANG_CSOUND :
            return L_CSOUND;
        case IDM_LANG_ERLANG :
            return L_ERLANG;
        case IDM_LANG_ESCRIPT :
            return L_ESCRIPT;
        case IDM_LANG_FORTH :
            return L_FORTH;
        case IDM_LANG_LATEX :
            return L_LATEX;
        case IDM_LANG_MMIXAL :
            return L_MMIXAL;
        case IDM_LANG_NIM :
            return L_NIM;
        case IDM_LANG_NNCRONTAB :
            return L_NNCRONTAB;
        case IDM_LANG_OSCRIPT :
            return L_OSCRIPT;
        case IDM_LANG_REBOL :
            return L_REBOL;
        case IDM_LANG_REGISTRY :
            return L_REGISTRY;
        case IDM_LANG_RUST :
            return L_RUST;
        case IDM_LANG_SPICE :
            return L_SPICE;
        case IDM_LANG_TXT2TAGS :
            return L_TXT2TAGS;
        case IDM_LANG_VISUALPROLOG:
            return L_VISUALPROLOG;
        case IDM_LANG_TYPESCRIPT:
            return L_TYPESCRIPT;
        case IDM_LANG_GDSCRIPT:
            return L_GDSCRIPT;
        case IDM_LANG_HOLLYWOOD:
            return L_HOLLYWOOD;
        case IDM_LANG_GOLANG:
            return L_GOLANG;
        case IDM_LANG_RAKU:
            return L_RAKU;
        case IDM_LANG_TOML:
            return L_TOML;
        case IDM_LANG_SAS:
            return L_SAS;
        case IDM_LANG_ERRORLIST:
            return L_ERRORLIST;
        case IDM_LANG_ESCSEQ:
            return L_ESCSEQ;
        case IDM_LANG_STTXT:
            return L_STTXT;
        case IDM_LANG_USER:
            return L_USER;
		default:
		{
			if (cmdID >= IDM_LANG_USER && cmdID <= IDM_LANG_USER_LIMIT)
			{
				return L_USER;
			}
			break;
		}
	}
	return L_EXTERNAL;
}

// Notepad_plus.cpp:7360-7385
// upstream Notepad_plus.cpp:7360: a static member of LanguageMenu instead of a member of Notepad_plus.
int LanguageMenu::getLangFromMenuName(const wchar_t * langName)
{
	int	id	= 0;
	wchar_t menuLangName[menuItemStrLenMax];

	for ( int i = IDM_LANG_C; i <= IDM_LANG_USER; ++i )
		if ( ::GetMenuString( _mainMenuHandle, i, menuLangName, menuItemStrLenMax, MF_BYCOMMAND ) )
			if ( !lstrcmp( langName, menuLangName ) )
			{
				id	= i;
				break;
			}

	if ( id == 0 )
	{
		for ( int i = IDM_LANG_USER + 1; i <= IDM_LANG_USER_LIMIT; ++i )
			if ( ::GetMenuString( _mainMenuHandle, i, menuLangName, menuItemStrLenMax, MF_BYCOMMAND ) )
				if ( !lstrcmp( langName, menuLangName ) )
				{
					id	= i;
					break;
				}
	}

	return id;
}

// upstream Notepad_plus.cpp:7387: takes the buffer's LangType (`buf->getLangType()`, :7393) instead of
// the Buffer, which NppCore does not have.
wstring LanguageMenu::getLangFromMenu(LangType langType)
{
	int	id;
	wstring userLangName;
	wchar_t menuLangName[menuItemStrLenMax]{};

	id = (NppParameters::getInstance()).langTypeToCommandID( langType );
	// upstream Notepad_plus.cpp:7394-7403: no buffer has a user-defined language before M4, so
	// `buf->isUserDefineLangExt()` is false, the condition always holds, and the else branch
	// (`buf->getUserDefineLangName()`) is left out.
	{
		::GetMenuString(_mainMenuHandle, id, menuLangName, menuItemStrLenMax, MF_BYCOMMAND);
		userLangName = menuLangName;
	}
	return	userLangName;
}
