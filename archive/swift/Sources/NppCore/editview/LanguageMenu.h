/* Notepad++ v8.9.9's Language menu as session.xml uses it, extracted for Tessera (M4a T3).
 *
 * Upstream these are members of Notepad_plus (Notepad_plus.h:542, 636-637) and read the text of the
 * live, possibly translated menu. Here they are static members of a class without state, and the menu
 * is the English one generated from Notepad_plus.rc (LanguageMenuStrings.h). LanguageMenu.cpp marks
 * every change.
 */

#pragma once

#include "LangType.h"

#include <string>

class LanguageMenu final
{
public:
	LanguageMenu() = delete;

	// Notepad_plus.h:542
	static LangType menuID2LangType(int cmdID);

	// Notepad_plus.h:636
	static int getLangFromMenuName(const wchar_t * langName);

	// upstream Notepad_plus.h:637: takes the buffer's LangType instead of the Buffer (see the body).
	static std::wstring getLangFromMenu(LangType langType);
};
