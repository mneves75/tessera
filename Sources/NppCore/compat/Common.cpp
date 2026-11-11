/* WcharMbcsConvertor: Notepad++'s own bodies, over the Win32 code page calls ENC-CP-1 implements.
 *
 * Everything from `const wchar_t* WcharMbcsConvertor::char2wchar` to the end of `wchar2char` is
 * MISC/Common/Common.cpp:396-602 of Notepad++ v8.9.9, copied unmodified: the same length handling,
 * the same UTF-8 split-character test (Utf8::characterStart/isValid), the same MB_ERR_INVALID_CHARS
 * retry that reports one unprocessed byte, and the same StringBuffer reuse. Encoding it differently
 * would change how files load and save, which is exactly what the upstream copy prevents.
 *
 * The Win32 functions it calls live in compat/windows.h and compat/Win32CodePages.cpp; their tables
 * are generated from Microsoft's and unicode.org's files by tools/gen-codepages.swift. There is no
 * CoreFoundation path and no substitute code page: an unknown code page fails as Win32 fails.
 */

#include "Common.h"

#include "Utf8.h"

#include <cstring>
#include <cwchar>

const wchar_t* WcharMbcsConvertor::char2wchar(const char* mbcs2Convert, size_t codepage, int lenMbcs, int* pLenWc, int* pBytesNotProcessed)
{
	// Do not process NULL pointer
	if (!mbcs2Convert)
		return nullptr;

	// Do not process empty strings
	if (lenMbcs == 0 || (lenMbcs == -1 && mbcs2Convert[0] == 0))
	{
		_wideCharStr.empty();
		return _wideCharStr;
	}

	UINT cp = static_cast<UINT>(codepage);
	int bytesNotProcessed = 0;
	int lenWc = 0;

	// If length not specified, simply convert without checking
	if (lenMbcs == -1)
	{
		lenWc = MultiByteToWideChar(cp, 0, mbcs2Convert, lenMbcs, NULL, 0);
	}
	// Otherwise, test if we are cutting a multi-byte character at end of buffer
	else if (cp == CP_UTF8) // For UTF-8, we know how to test it
	{
		int indexOfLastChar = Utf8::characterStart(mbcs2Convert, lenMbcs - 1); // get index of last character
		if (indexOfLastChar != 0 && !Utf8::isValid(mbcs2Convert + indexOfLastChar, lenMbcs - indexOfLastChar)) // if it is not valid we do not process it right now (unless its the only character in string, to ensure that we always progress, e.g. that bytesNotProcessed < lenMbcs)
		{
			bytesNotProcessed = lenMbcs - indexOfLastChar;
		}
		lenWc = MultiByteToWideChar(cp, 0, mbcs2Convert, lenMbcs - bytesNotProcessed, NULL, 0);
	}
	else // For other encodings, ask system if there are any invalid characters; note that it will not correctly know if last character is cut when there are invalid characters inside the text
	{
		lenWc = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, mbcs2Convert, lenMbcs, NULL, 0);
		if (lenWc == 0 && GetLastError() == ERROR_NO_UNICODE_TRANSLATION)
		{
			// Test without last byte
			if (lenMbcs > 1) lenWc = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, mbcs2Convert, lenMbcs - 1, NULL, 0);
			if (lenWc == 0) // don't have to check that the error is still ERROR_NO_UNICODE_TRANSLATION, since only the length parameter changed
			{
				// TODO: should warn user about incorrect loading due to invalid characters
				// We still load the file, but the system will either strip or replace invalid characters (including the last character, if cut in half)
				lenWc = MultiByteToWideChar(cp, 0, mbcs2Convert, lenMbcs, NULL, 0);
			}
			else
			{
				// We found a valid text by removing one byte.
				bytesNotProcessed = 1;
			}
		}
		else if (lenWc == 0)
		{
			lenWc = MultiByteToWideChar(cp, 0, mbcs2Convert, lenMbcs, NULL, 0);
		}
	}

	if (lenWc > 0)
	{
		_wideCharStr.sizeTo(lenWc);
		MultiByteToWideChar(cp, 0, mbcs2Convert, lenMbcs - bytesNotProcessed, _wideCharStr, lenWc);
		if (lenMbcs == -1)
			_wideCharStr[lenWc - 1] = '\0';
		else
			_wideCharStr[lenWc] = '\0';
	}
	else
		_wideCharStr.empty();

	if (pLenWc)
		*pLenWc = lenWc;
	if (pBytesNotProcessed)
		*pBytesNotProcessed = bytesNotProcessed;

	return _wideCharStr;
}


// "mstart" and "mend" are pointers to indexes in mbcs2Convert,
// which are converted to the corresponding indexes in the returned wchar_t string.
const wchar_t* WcharMbcsConvertor::char2wchar(const char* mbcs2Convert, size_t codepage, intptr_t* mstart, intptr_t* mend, int mbcsLen)
{
	// Do not process NULL pointer
	if (!mbcs2Convert) return NULL;

	if (mbcsLen == 0 || (mbcsLen == -1 && mbcs2Convert[0] == 0))
	{
		_wideCharStr.empty();
		*mstart = 0;
		*mend = 0;
		return _wideCharStr;
	}

	UINT cp = static_cast<UINT>(codepage);
	int len = MultiByteToWideChar(cp, 0, mbcs2Convert, mbcsLen ? mbcsLen : -1, NULL, 0);

	if (len > 0)
	{
		_wideCharStr.sizeTo(len);
		len = MultiByteToWideChar(cp, 0, mbcs2Convert, mbcsLen ? mbcsLen : -1, _wideCharStr, len);
		if (mbcsLen == -1) // added
			_wideCharStr[len - 1] = '\0';
		else
			_wideCharStr[len] = '\0';

		const intptr_t mbcsLen2 = mbcsLen ? mbcsLen : static_cast<intptr_t>(std::strlen(mbcs2Convert));
		if (*mstart < mbcsLen2 && *mend <= mbcsLen2)
		{
			*mstart = MultiByteToWideChar(cp, 0, mbcs2Convert, static_cast<int>(*mstart), _wideCharStr, 0);
			*mend = MultiByteToWideChar(cp, 0, mbcs2Convert, static_cast<int>(*mend), _wideCharStr, 0);
			if (*mstart >= len || *mend > len)
			{
				*mstart = 0;
				*mend = 0;
			}
		}
	}
	else
	{
		_wideCharStr.empty();
		*mstart = 0;
		*mend = 0;
	}
	return _wideCharStr;
}


const char* WcharMbcsConvertor::wchar2char(const wchar_t* wcharStr2Convert, size_t codepage, int lenWc, int* pLenMbcs)
{
	if (!wcharStr2Convert)
		return nullptr;

	if (lenWc == 0 || (lenWc == -1 && wcharStr2Convert[0] == 0))
	{
		_multiByteStr.empty();
		return _multiByteStr;
	}

	UINT cp = static_cast<UINT>(codepage);
	int lenMbcs = WideCharToMultiByte(cp, 0, wcharStr2Convert, lenWc, NULL, 0, NULL, NULL);
	if (lenMbcs > 0)
	{
		_multiByteStr.sizeTo(lenMbcs);
		WideCharToMultiByte(cp, 0, wcharStr2Convert, lenWc, _multiByteStr, lenMbcs, NULL, NULL);
		if (lenWc == -1)
			_multiByteStr[lenMbcs - 1] = '\0';
		else
			_multiByteStr[lenMbcs] = '\0';
	}
	else
		_multiByteStr.empty();

	if (pLenMbcs)
		*pLenMbcs = lenMbcs;
	return _multiByteStr;
}


const char* WcharMbcsConvertor::wchar2char(const wchar_t* wcharStr2Convert, size_t codepage, intptr_t* mstart, intptr_t* mend, int wcharLenIn, int* lenOut)
{
	if (!wcharStr2Convert)
		return nullptr;

	if (wcharLenIn == 0 || (wcharLenIn == -1 && wcharStr2Convert[0] == 0))
	{
		_multiByteStr.empty();
		*mstart = 0;
		*mend = 0;
		return _multiByteStr;
	}

	UINT cp = static_cast<UINT>(codepage);

	int len = WideCharToMultiByte(cp, 0, wcharStr2Convert, wcharLenIn ? wcharLenIn : -1, NULL, 0, NULL, NULL);

	if (len > 0)
	{
		_multiByteStr.sizeTo(len);
		len = WideCharToMultiByte(cp, 0, wcharStr2Convert, wcharLenIn ? wcharLenIn : -1, _multiByteStr, len, NULL, NULL);
		if (wcharLenIn == -1)
			_multiByteStr[len - 1] = '\0';
		else
			_multiByteStr[len] = '\0';

		const intptr_t wcharLenIn2 = wcharLenIn ? wcharLenIn : static_cast<intptr_t>(std::wcslen(wcharStr2Convert));
		if (*mstart < wcharLenIn2 && *mend < wcharLenIn2)
		{
			*mstart = ::WideCharToMultiByte(cp, 0, wcharStr2Convert, static_cast<int>(*mstart), nullptr, 0, nullptr, nullptr);
			*mend = ::WideCharToMultiByte(cp, 0, wcharStr2Convert, static_cast<int>(*mend), nullptr, 0, nullptr, nullptr);
			if (*mstart >= len || *mend > len)
			{
				*mstart = 0;
				*mend = 0;
			}
		}
	}
	else
	{
		_multiByteStr.empty();
		*mstart = 0;
		*mend = 0;
	}

	if (lenOut)
		*lenOut = len;
	return _multiByteStr;
}

// Common.cpp:324-359, for the languages-and-styles extract (ADR 0009). _wcsicmp is wcscasecmp
// through a target define (Package.swift).
bool isInList(const wchar_t* token, const wchar_t* list)
{
	if ((!token) || (!list))
		return false;

	static constexpr size_t wordLen = 64;
	const size_t listLen = std::wcslen(list);

	wchar_t word[wordLen] = { L'\0' };
	size_t i = 0;
	size_t j = 0;

	for (; i <= listLen; ++i)
	{
		if ((list[i] == L' ') || (list[i] == L'\0'))
		{
			if (j != 0)
			{
				word[j] = '\0';
				j = 0;

				if (!::_wcsicmp(token, word))
					return true;
			}
		}
		else
		{
			word[j] = list[i];
			++j;

			if (j >= wordLen)
				return false;
		}
	}
	return false;
}

// Common.cpp:605-631
std::wstring string2wstring(const std::string& rString, UINT codepage)
{
	// includes null terminator
	const int len = ::MultiByteToWideChar(codepage, 0, rString.c_str(), -1, nullptr, 0);
	if (len > 0)
	{
		auto str = std::wstring(len, L'\0');
		::MultiByteToWideChar(codepage, 0, rString.c_str(), -1, str.data(), len);
		str.resize(static_cast<size_t>(len) - 1); // remove extra null terminator
		return str;
	}
	return L"";
}

std::string wstring2string(const std::wstring& rwString, UINT codepage)
{
	// includes null terminator
	const int len = ::WideCharToMultiByte(codepage, 0, rwString.c_str(), -1, nullptr, 0, nullptr, nullptr);
	if (len > 0)
	{
		auto str = std::string(len, '\0');
		::WideCharToMultiByte(codepage, 0, rwString.c_str(), -1, str.data(), len, nullptr, nullptr);
		str.resize(static_cast<size_t>(len) - 1); // remove extra null terminator
		return str;
	}
	return "";
}

// Common.cpp:1549-1570
int nbDigitsFromNbLines(size_t nbLines)
{
	int nbDigits = 0; // minimum number of digit should be 4
	if (nbLines < 10) nbDigits = 1;
	else if (nbLines < 100) nbDigits = 2;
	else if (nbLines < 1000) nbDigits = 3;
	else if (nbLines < 10000) nbDigits = 4;
	else if (nbLines < 100000) nbDigits = 5;
	else if (nbLines < 1000000) nbDigits = 6;
	else // rare case
	{
		nbDigits = 7;
		nbLines /= 10000000;

		while (nbLines)
		{
			nbLines /= 10;
			++nbDigits;
		}
	}
	return nbDigits;
}
