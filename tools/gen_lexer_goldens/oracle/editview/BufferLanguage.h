/* Notepad++ v8.9.9's choice of a file's language (ADR 0009, 02-formats/langs.md).
 *
 * BufferLanguage::langFromFileName is the language half of Buffer::setFileName (Buffer.cpp:311-344):
 * the extension lookup (LANG-EXT-1..3) and the exact-name table (LANG-NAME-1).
 * FileManager::detectLanguageFromTextBeginning is upstream's static member (Buffer.cpp:1947-2039,
 * LANG-HEAD-1); FileManager is a namespace here because the rest of the class is the file manager.
 */

#pragma once

#include "NppParameters.h"

#include <cstddef>
#include <string>

namespace BufferLanguage
{
	/// The language Buffer::setFileName gives `fullPathName` (a path or a bare file name). Uses the
	/// languages and lexer extensions `nppParamInst` read.
	LangType langFromFileName(NppParameters& nppParamInst, const std::wstring& fullPathName);
}

namespace FileManager
{
	// Buffer.h: `static LangType detectLanguageFromTextBeginning(const unsigned char *data, size_t dataLen);`
	LangType detectLanguageFromTextBeginning(const unsigned char *data, size_t dataLen);
}
