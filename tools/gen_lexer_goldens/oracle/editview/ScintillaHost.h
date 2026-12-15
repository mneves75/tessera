/* What the languages-and-styles extract needs from the view it styles (ADR 0009, ADR 0008).
 *
 * Kept apart from ScintillaEditView.h so the Objective-C++ bridge can implement it without seeing
 * Notepad++'s `Style`, whose name collides with MacTypes.h's `typedef unsigned char Style`, which
 * Foundation imports.
 */

#pragma once

#include <cstdint>

class ScintillaHost
{
public:
	virtual ~ScintillaHost() = default;
	/// One Scintilla message, exactly as upstream's _pScintillaFunc receives it.
	virtual intptr_t message(unsigned int msg, uintptr_t wParam, intptr_t lParam) = 0;
	/// Lexilla's CreateLexer(name) followed by SCI_SETILEXER. False when the engine has no such lexer.
	virtual bool createLexer(const char* lexerName) = 0;
};
