/* Notepad++ v8.9.9's choice of a file's language, extracted for Tessera (ADR 0009).
 *
 *   the language half of Buffer::setFileName ........ Buffer.cpp:311-344
 *   FileManager::detectLanguageFromTextBeginning ...... Buffer.cpp:1947-2039
 *
 * The bodies are upstream's. Each change carries `// upstream Buffer.cpp:<line>: <what changed>`
 * immediately above it. The Win32 path helpers setFileName calls are at the top of this file.
 */

#include "BufferLanguage.h"

#include <algorithm>
#include <cwchar>
#include <string>

namespace
{
	// upstream Buffer.cpp:292 and 313: PathFindFileName and PathFindExtension (shlwapi) on the full
	// path. PathFindFileName answers the text after the last separator; PathFindExtension answers the
	// last '.' of that name, where a space or a separator after a dot discards it, or the end of the
	// string when there is none (Wine 10.0 dlls/kernelbase/path.c, PathFindExtensionW). Both separator
	// forms are recognised: '/' is a macOS path's, '\\' a Windows path's.
	const wchar_t* PathFindFileName(const wchar_t* path)
	{
		const wchar_t* name = path;
		for (const wchar_t* p = path; *p; ++p)
		{
			if (*p == L'/' || *p == L'\\')
				name = p + 1;
		}
		return name;
	}

	wchar_t* PathFindExtension(const wchar_t* path)
	{
		const wchar_t* lastpoint = nullptr;
		const wchar_t* p = path;
		for (; *p; ++p)
		{
			if (*p == L'\\' || *p == L'/' || *p == L' ')
				lastpoint = nullptr;
			else if (*p == L'.')
				lastpoint = p;
		}
		return const_cast<wchar_t*>(lastpoint ? lastpoint : p);
	}
}

// upstream Buffer.cpp:280-345: Buffer::setFileName stores the name in the buffer, compacts the tab
// label, tests for a network path and then decides the language. Only the language decision is the
// extract's; it takes the full path and returns the language instead of setting Buffer::_lang.
LangType BufferLanguage::langFromFileName(NppParameters& nppParamInst, const std::wstring& fullPathName)
{
	const std::wstring _fullPathName = fullPathName;
	const wchar_t* _fileName = PathFindFileName(_fullPathName.c_str());

// Buffer.cpp:311-344
	// for _lang
	LangType determinedLang = L_TEXT;
	wchar_t *ext = PathFindExtension(_fullPathName.c_str());
	if (*ext == '.') // extension found
	{
		ext += 1;

		// upstream Buffer.cpp:318-329: a user-defined language that claims the extension wins
		// (getUserDefinedLangNameFromExt) and its name goes to Buffer::_userLangExt. User-defined
		// languages are M4 (LANG-EXT-1), so only the supported-language lookup remains.
		determinedLang = nppParamInst.getLangFromExt(ext);
	}

	if (determinedLang == L_TEXT)	// language can probably be refined
	{
		if ((_wcsicmp(_fileName, L"makefile") == 0) || (_wcsicmp(_fileName, L"GNUmakefile") == 0))
			determinedLang = L_MAKEFILE;
		else if (_wcsicmp(_fileName, L"CmakeLists.txt") == 0)
			determinedLang = L_CMAKE;
		else if ((_wcsicmp(_fileName, L"SConstruct") == 0) || (_wcsicmp(_fileName, L"SConscript") == 0) || (_wcsicmp(_fileName, L"wscript") == 0))
			determinedLang = L_PYTHON;
		else if ((_wcsicmp(_fileName, L"Rakefile") == 0) || (_wcsicmp(_fileName, L"Vagrantfile") == 0))
			determinedLang = L_RUBY;
		else if ((_wcsicmp(_fileName, L"crontab") == 0) || (_wcsicmp(_fileName, L"PKGBUILD") == 0) || (_wcsicmp(_fileName, L"APKBUILD") == 0))
			determinedLang = L_BASH;
	}

	return determinedLang;
}

// Buffer.cpp:1947-2039
LangType FileManager::detectLanguageFromTextBeginning(const unsigned char *data, size_t dataLen)
{
	struct FirstLineLanguages
	{
		std::string pattern;
		LangType lang;
	};

	// Is the buffer at least the size of a BOM?
	if (dataLen <= 3)
		return L_TEXT;

	// Eliminate BOM if present
	size_t i = 0;
	if ((data[0] == 0xEF && data[1] == 0xBB && data[2] == 0xBF) || // UTF8 BOM
		(data[0] == 0xFE && data[1] == 0xFF && data[2] == 0x00) || // UTF16 BE BOM
		(data[0] == 0xFF && data[1] == 0xFE && data[2] == 0x00))   // UTF16 LE BOM
		i += 3;

	// Skip any space-like char
	for (; i < dataLen; ++i)
	{
		if (data[i] != ' ' && data[i] != '\t' && data[i] != '\n' && data[i] != '\r')
			break;
	}

	if (i == dataLen)
		return L_TEXT;

	// Create the buffer to need to test
	const size_t longestLength = std::min<size_t>(40, dataLen - i); // shebangs can be large
	std::string buf2Test = std::string((const char *)data + i, longestLength);

	// Is there a \r or \n in the buffer? If so, truncate it
	auto cr = buf2Test.find("\r");
	auto nl = buf2Test.find("\n");
	auto crnl = std::min<size_t>(cr, nl);
	if (crnl != std::string::npos && crnl < longestLength)
		buf2Test = std::string((const char *)data + i, crnl);

	// First test for a Unix-like Shebang
	// See https://en.wikipedia.org/wiki/Shebang_%28Unix%29 for more details about Shebang
	std::string shebang = "#!";

	size_t foundPos = buf2Test.find(shebang);
	if (foundPos == 0)
	{
		// Make a list of the most commonly used languages
		const size_t NB_SHEBANG_LANGUAGES = 6;
		FirstLineLanguages ShebangLangs[NB_SHEBANG_LANGUAGES] = {
			{ "sh",		L_BASH },
			{ "python", L_PYTHON },
			{ "perl",	L_PERL },
			{ "php",	L_PHP },
			{ "ruby",	L_RUBY },
			{ "node",	L_JAVASCRIPT }
		};

		// Go through the list of languages
		for (i = 0; i < NB_SHEBANG_LANGUAGES; ++i)
		{
			if (buf2Test.find(ShebangLangs[i].pattern) != std::string::npos)
			{
				return ShebangLangs[i].lang;
			}
		}

		// Unrecognized shebang (there is always room for improvement ;-)
		return L_TEXT;
	}

	// Are there any other patterns we know off?
	const size_t NB_FIRST_LINE_LANGUAGES = 5;
	FirstLineLanguages languages[NB_FIRST_LINE_LANGUAGES] = {
		{ "<?xml",			L_XML },
		{ "<?php",			L_PHP },
		{ "<html",			L_HTML },
		{ "<!DOCTYPE html",	L_HTML },
		{ "<?",				L_PHP } // MUST be after "<?php" and "<?xml" to get the result as accurate as possible
	};

	for (i = 0; i < NB_FIRST_LINE_LANGUAGES; ++i)
	{
		foundPos = buf2Test.find(languages[i].pattern);
		if (foundPos == 0)
		{
			return languages[i].lang;
		}
	}

	// Unrecognized first line, we assume it is a text file for now
	return L_TEXT;
}
