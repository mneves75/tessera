/* Minimal Common.h for NppCore: WcharMbcsConvertor with Notepad++'s signatures.
 *
 * Utf8_16 does not use it, but both load (Buffer.cpp:2295-2304) and save (Buffer.cpp:1380-1370,
 * 1463) route every character-set conversion through it, and the conversion must carry the same
 * contract: bytes in one code page to text and back, with the count of trailing bytes that formed
 * an incomplete multibyte character (the caller carries them into the next 128 KiB block).
 *
 * The public surface below is copied from MISC/Common/Common.h:61-133 of Notepad++ v8.9.9,
 * including the StringBuffer helper, so a call site written against upstream compiles unchanged.
 * The bodies live in Common.cpp and are implemented with CoreFoundation (Windows code page ->
 * CFStringEncoding) instead of MultiByteToWideChar/WideCharToMultiByte:
 *  - unmappable characters save as '?', WideCharToMultiByte's default character;
 *  - one wchar_t per code point, because macOS wchar_t is 32 bits (Windows' is 16).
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

	/// Whether this build can convert through `codepage` at all. ENC-CP-1 forbids substituting a
	/// different table, so an unsupported code page is a caller-visible error, not a conversion.
	static bool isCodePageSupported(size_t codepage);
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
