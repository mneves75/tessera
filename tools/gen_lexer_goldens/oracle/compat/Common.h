/* Common.h for NppCore: WcharMbcsConvertor, exactly as Notepad++ declares it.
 *
 * Utf8_16 does not use it, but both load (Buffer.cpp:2292-2298) and save (Buffer.cpp:1623-1638)
 * route every character-set conversion through it, and the conversion must carry the same contract:
 * bytes in one code page to text and back, with the count of trailing bytes that formed an
 * incomplete multibyte character (the caller carries them into the next 128 KiB block).
 *
 * The class below is MISC/Common/Common.h:61-133 of Notepad++ v8.9.9, signatures and StringBuffer
 * verbatim, so a call site written against upstream compiles unchanged. Common.cpp holds the bodies
 * copied from MISC/Common/Common.cpp:396-600, which call MultiByteToWideChar and
 * WideCharToMultiByte; compat/windows.h declares those and compat/Win32CodePages.cpp implements
 * them over the tables ENC-CP-1 generates from Microsoft's and unicode.org's data. No CoreFoundation
 * and no substitute table: a code page this build has no table for is a Win32 error.
 */

#pragma once

#include "windows.h"

#include <algorithm>
#include <cstdint>
#include <string>

class WcharMbcsConvertor final
{
public:
	static WcharMbcsConvertor& getInstance() {
		static WcharMbcsConvertor instance;
		return instance;
	}

	const wchar_t* char2wchar(const char* mbcs2Convert, size_t codepage, int lenMbcs = -1, int* pLenWc = nullptr, int* pBytesNotProcessed = NULL);
	const wchar_t* char2wchar(const char* mbcs2Convert, size_t codepage, intptr_t* mstart, intptr_t* mend, int mbcsLen = 0);
	size_t getSizeW() const { return _wideCharStr.size(); }
	const char* wchar2char(const wchar_t* wcharStr2Convert, size_t codepage, int lenWc = -1, int* pLenMbcs = nullptr);
	const char* wchar2char(const wchar_t* wcharStr2Convert, size_t codepage, intptr_t* mstart, intptr_t* mend, int wcharLenIn = 0, int* lenOut = nullptr);
	size_t getSizeA() const { return _multiByteStr.size(); }

	const char* encode(UINT fromCodepage, UINT toCodepage, const char* txt2Encode, int lenIn = -1, int* pLenOut = NULL, int* pBytesNotProcessed = NULL) {
		int lenWc = 0;
		const wchar_t* strW = char2wchar(txt2Encode, fromCodepage, lenIn, &lenWc, pBytesNotProcessed);
		return wchar2char(strW, toCodepage, lenWc, pLenOut);
	}

protected:
	WcharMbcsConvertor() = default;
	~WcharMbcsConvertor() = default;

	WcharMbcsConvertor(const WcharMbcsConvertor&) = delete;
	WcharMbcsConvertor& operator= (const WcharMbcsConvertor&) = delete;

	WcharMbcsConvertor(WcharMbcsConvertor&&) = delete;
	WcharMbcsConvertor& operator= (WcharMbcsConvertor&&) = delete;

	template <class T> class StringBuffer final
	{
	public:
		~StringBuffer() { if (_allocLen) delete[] _str; }

		void sizeTo(size_t size) {
			if (_allocLen < size + 1)
			{
				if (_allocLen)
					delete[] _str;
				_allocLen = std::max<size_t>(size + 1, initSize);
				_str = new T[_allocLen]{};
			}
			_dataLen = size;
		}

		void empty() {
			static T nullStr = 0;
			if (_allocLen == 0)
				_str = &nullStr;
			else
				_str[0] = 0;
			_dataLen = 0;
		}

		size_t size() const { return _dataLen; }
		operator T* () { return _str; }
		operator const T* () const { return _str; }

	protected:
		static constexpr int initSize = 1024;
		size_t _allocLen = 0;
		size_t _dataLen = 0;
		T* _str = nullptr;
	};

	StringBuffer<char> _multiByteStr;
	StringBuffer<wchar_t> _wideCharStr;
};

// MISC/Common/Common.h:47-49 and 194, declared as upstream does, for the languages-and-styles extract
// (ADR 0009). The bodies are in Common.cpp, copied from Common.cpp:324-359, 605-631 and 1549-1570.
// A wchar_t string holds one UTF-16 code unit per element (see compat/windows.h).
std::wstring string2wstring(const std::string& rString, UINT codepage = CP_UTF8);
std::string wstring2string(const std::wstring& rwString, UINT codepage = CP_UTF8);
bool isInList(const wchar_t* token, const wchar_t* list);

int nbDigitsFromNbLines(size_t nbLines);
