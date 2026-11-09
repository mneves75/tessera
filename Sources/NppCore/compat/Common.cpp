/* WcharMbcsConvertor on CoreFoundation: Windows code page <-> text, Notepad++'s contract.
 *
 * Every conversion goes through CFStringCreateWithBytes / CFStringGetBytes with the
 * CFStringEncoding that CFStringConvertWindowsCodepageToEncoding maps the Win32 code page to, which
 * is the same table Windows' code pages describe (1252, 932, 28591, 437, 874, 20866, ...).
 *
 * Contract kept from MISC/Common/Common.cpp:396-560:
 *  - a code page input may end in an incomplete multibyte character; that many trailing bytes are
 *    reported through pBytesNotProcessed so the caller carries them into the next block. For UTF-8
 *    the vendored Utf8.h helpers decide it (upstream: Common.cpp:414-424); for other code pages the
 *    same retry-without-the-last-byte test is used (Common.cpp:426-450);
 *  - bytes that no sequence of the code page accepts become U+FFFD for UTF-8 and '?' otherwise,
 *    Windows' replacement characters, instead of failing the load;
 *  - an output character with no sequence in the target code page becomes '?', the default char
 *    WideCharToMultiByte uses when lpDefaultChar is null (lossy save, 05-encodings.md ENC-SAVE-1).
 *
 * One difference, forced by the platform: macOS wchar_t is 32 bits, so one wchar_t holds one code
 * point (Windows' holds one UTF-16 unit, two for a supplementary character). The counts in
 * pLenWc/pLenMbcs and the returned buffers are self-consistent, which is what encode() needs.
 */

#include "Common.h"

#include <CoreFoundation/CoreFoundation.h>

#include <cstring>
#include <cwchar>
#include <vector>

#include "Utf8.h"

namespace {

constexpr UINT kUtf8CodePage = 65001;

CFStringEncoding cfEncodingForCodePage(size_t codePage)
{
	if (codePage == kUtf8CodePage)
		return kCFStringEncodingUTF8;
	const CFStringEncoding encoding = CFStringConvertWindowsCodepageToEncoding(static_cast<uint32_t>(codePage));
	return encoding == kCFStringEncodingInvalidId ? kCFStringEncodingISOLatin1 : encoding;
}

/* Strict: null when the bytes are not a complete, valid sequence in that code page. */
CFStringRef createStringStrict(const char *bytes, size_t length, CFStringEncoding encoding)
{
	return CFStringCreateWithBytes(kCFAllocatorDefault, reinterpret_cast<const UInt8 *>(bytes),
								   static_cast<CFIndex>(length), encoding, false);
}

/* The longest valid stretch from `start`; 0 when not even one byte starts a valid character. */
size_t validStretch(const char *bytes, size_t length, size_t start, CFStringEncoding encoding)
{
	for (size_t candidate = std::min<size_t>(4, length - start); candidate > 0; --candidate)
	{
		CFStringRef piece = createStringStrict(bytes + start, candidate, encoding);
		if (piece)
		{
			CFRelease(piece);
			return candidate;
		}
	}
	return 0;
}

/* Lenient: valid stretches are kept and each rejected byte becomes `replacement`. */
CFStringRef createStringLenient(const char *bytes, size_t length, size_t start, CFStringEncoding encoding,
								UniChar replacement)
{
	CFMutableStringRef result = CFStringCreateMutable(kCFAllocatorDefault, 0);
	if (!result)
		return nullptr;

	size_t position = start;
	while (position < length)
	{
		const size_t stretch = validStretch(bytes, length, position, encoding);
		if (stretch > 0)
		{
			CFStringRef piece = createStringStrict(bytes + position, stretch, encoding);
			CFStringAppend(result, piece);
			CFRelease(piece);
			position += stretch;
		}
		else
		{
			CFStringAppendCharacters(result, &replacement, 1);
			++position;
		}
	}
	return result;
}

/* One wchar_t per code point: surrogate pairs are recombined, lone ones become U+FFFD. */
std::vector<wchar_t> codePointsFromString(CFStringRef string)
{
	const CFIndex length = CFStringGetLength(string);
	std::vector<UniChar> units(static_cast<size_t>(length));
	if (length > 0)
		CFStringGetCharacters(string, CFRangeMake(0, length), units.data());

	std::vector<wchar_t> codePoints;
	codePoints.reserve(static_cast<size_t>(length));
	for (CFIndex index = 0; index < length; ++index)
	{
		const UniChar unit = units[static_cast<size_t>(index)];
		if (unit >= 0xD800 && unit <= 0xDBFF && index + 1 < length)
		{
			const UniChar low = units[static_cast<size_t>(index) + 1];
			if (low >= 0xDC00 && low <= 0xDFFF)
			{
				codePoints.push_back(static_cast<wchar_t>(
					0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)));
				++index;
				continue;
			}
		}
		codePoints.push_back(unit >= 0xD800 && unit <= 0xDFFF ? 0xFFFD : static_cast<wchar_t>(unit));
	}
	return codePoints;
}

/* Supplementary code points become surrogate pairs; a lone surrogate becomes U+FFFD. */
CFStringRef createStringFromCodePoints(const wchar_t *text, CFIndex count)
{
	std::vector<UniChar> units;
	units.reserve(static_cast<size_t>(count));
	for (CFIndex index = 0; index < count; ++index)
	{
		uint32_t code = static_cast<uint32_t>(text[index]);
		if (code >= 0x10000 && code <= 0x10FFFF)
		{
			code -= 0x10000;
			units.push_back(static_cast<UniChar>(0xD800 + (code >> 10)));
			units.push_back(static_cast<UniChar>(0xDC00 + (code & 0x3FF)));
		}
		else
		{
			units.push_back(code >= 0xD800 && code <= 0xDFFF ? 0xFFFD : static_cast<UniChar>(code));
		}
	}
	return CFStringCreateWithCharacters(kCFAllocatorDefault, units.data(), static_cast<CFIndex>(units.size()));
}

size_t lengthWithoutTerminator(const char *bytes, int length)
{
	return length == -1 ? std::strlen(bytes) : static_cast<size_t>(length);
}

/* Code points produced by the first `byteCount` bytes; Windows' MultiByteToWideChar(..., byteCount). */
int wideLengthOfPrefix(const char *bytes, size_t byteCount, size_t codePage)
{
	if (byteCount == 0)
		return 0;
	CFStringRef piece = createStringStrict(bytes, byteCount, cfEncodingForCodePage(codePage));
	if (!piece)
		return 0;
	const int count = static_cast<int>(CFStringGetLength(piece));
	CFRelease(piece);
	return count;
}

int multiByteLengthOfPrefix(const wchar_t *text, int count, size_t codePage)
{
	if (count <= 0)
		return 0;
	CFStringRef piece = createStringFromCodePoints(text, count);
	if (!piece)
		return 0;
	CFIndex used = 0;
	CFStringGetBytes(piece, CFRangeMake(0, CFStringGetLength(piece)), cfEncodingForCodePage(codePage), '?',
					 false, nullptr, 0, &used);
	CFRelease(piece);
	return static_cast<int>(used);
}

}  // namespace

const wchar_t *WcharMbcsConvertor::char2wchar(const char *mbcs2Convert, size_t codepage, int lenMbcs, int *pLenWc,
											  int *pBytesNotProcessed)
{
	if (!mbcs2Convert)
		return nullptr;

	if (lenMbcs == 0 || (lenMbcs == -1 && mbcs2Convert[0] == 0))
	{
		_wideCharStr.empty();
		return _wideCharStr;
	}

	const UINT cp = static_cast<UINT>(codepage);
	const size_t total = lengthWithoutTerminator(mbcs2Convert, lenMbcs);
	size_t bytesNotProcessed = 0;
	CFStringEncoding encoding = cfEncodingForCodePage(cp);
	CFStringRef converted = nullptr;

	if (lenMbcs == -1)
	{
		converted = createStringStrict(mbcs2Convert, total, encoding);
	}
	else if (cp == kUtf8CodePage)
	{
		// For UTF-8 we know how to test whether the buffer ends inside a character.
		const int indexOfLastChar = Utf8::characterStart(mbcs2Convert, lenMbcs - 1);
		if (indexOfLastChar != 0 && !Utf8::isValid(mbcs2Convert + indexOfLastChar, lenMbcs - indexOfLastChar))
			bytesNotProcessed = static_cast<size_t>(lenMbcs - indexOfLastChar);

		converted = createStringStrict(mbcs2Convert, total - bytesNotProcessed, encoding);
	}
	else
	{
		// For other encodings, ask whether the last byte is the start of a cut character.
		converted = createStringStrict(mbcs2Convert, total, encoding);
		if (!converted && total > 1)
		{
			CFStringRef withoutLastByte = createStringStrict(mbcs2Convert, total - 1, encoding);
			if (withoutLastByte)
			{
				bytesNotProcessed = 1;
				converted = withoutLastByte;
			}
		}
	}

	if (!converted)
	{
		converted = createStringLenient(mbcs2Convert, total, 0, encoding,
										cp == kUtf8CodePage ? UniChar(0xFFFD) : UniChar('?'));
	}

	if (!converted)
	{
		_wideCharStr.empty();
		if (pLenWc)
			*pLenWc = 0;
		if (pBytesNotProcessed)
			*pBytesNotProcessed = 0;
		return _wideCharStr;
	}

	const std::vector<wchar_t> codePoints = codePointsFromString(converted);
	CFRelease(converted);

	const int lenWc = static_cast<int>(codePoints.size());
	if (lenWc > 0)
	{
		_wideCharStr.sizeTo(static_cast<size_t>(lenWc));
		std::memcpy(static_cast<void *>(_wideCharStr), codePoints.data(), static_cast<size_t>(lenWc) * sizeof(wchar_t));
		_wideCharStr[static_cast<size_t>(lenWc)] = 0;
	}
	else
		_wideCharStr.empty();

	if (pLenWc)
		*pLenWc = lenWc;
	if (pBytesNotProcessed)
		*pBytesNotProcessed = static_cast<int>(bytesNotProcessed);

	return _wideCharStr;
}

const wchar_t *WcharMbcsConvertor::char2wchar(const char *mbcs2Convert, size_t codepage, intptr_t *mstart, intptr_t *mend,
											  int mbcsLen)
{
	if (!mbcs2Convert)
		return nullptr;

	if (mbcsLen == 0 || (mbcsLen == -1 && mbcs2Convert[0] == 0))
	{
		_wideCharStr.empty();
		*mstart = 0;
		*mend = 0;
		return _wideCharStr;
	}

	char2wchar(mbcs2Convert, codepage, mbcsLen ? mbcsLen : -1, nullptr, nullptr);
	const int len = static_cast<int>(_wideCharStr.size());
	const size_t mbcsLength = mbcsLen ? static_cast<size_t>(mbcsLen) : std::strlen(mbcs2Convert);

	if (*mstart < static_cast<intptr_t>(mbcsLength) && *mend <= static_cast<intptr_t>(mbcsLength))
	{
		*mstart = wideLengthOfPrefix(mbcs2Convert, static_cast<size_t>(*mstart), codepage);
		*mend = wideLengthOfPrefix(mbcs2Convert, static_cast<size_t>(*mend), codepage);
		if (*mstart >= len || *mend > len)
		{
			*mstart = 0;
			*mend = 0;
		}
	}

	return _wideCharStr;
}

const char *WcharMbcsConvertor::wchar2char(const wchar_t *wcharStr2Convert, size_t codepage, int lenWc, int *pLenMbcs)
{
	if (!wcharStr2Convert)
		return nullptr;

	if (lenWc == 0 || (lenWc == -1 && wcharStr2Convert[0] == 0))
	{
		_multiByteStr.empty();
		return _multiByteStr;
	}

	const UINT cp = static_cast<UINT>(codepage);
	const int count = lenWc == -1 ? static_cast<int>(std::wcslen(wcharStr2Convert)) : lenWc;

	// No Windows single-byte or DBCS code page maps a supplementary character, and Windows replaces
	// the character, not each of its two UTF-16 units, with the default character. Substituting one
	// '?' per code point keeps that count; the CFString holds one unit per code point otherwise.
	std::vector<wchar_t> narrowable;
	const wchar_t *text = wcharStr2Convert;
	if (cp != kUtf8CodePage)
	{
		narrowable.assign(wcharStr2Convert, wcharStr2Convert + count);
		for (wchar_t &codePoint : narrowable)
		{
			if (codePoint > 0xFFFF)
				codePoint = L'?';
		}
		text = narrowable.data();
	}

	CFStringRef converted = createStringFromCodePoints(text, count);
	if (!converted)
	{
		_multiByteStr.empty();
		if (pLenMbcs)
			*pLenMbcs = 0;
		return _multiByteStr;
	}

	const CFRange whole = CFRangeMake(0, CFStringGetLength(converted));
	CFIndex needed = 0;
	// '?' is WideCharToMultiByte's default character: an unmappable character saves as '?'.
	const Boolean okay = CFStringGetBytes(converted, whole, cfEncodingForCodePage(cp), '?', false, nullptr, 0, &needed);

	const int lenMbcs = okay ? static_cast<int>(needed) : 0;
	if (lenMbcs > 0)
	{
		_multiByteStr.sizeTo(static_cast<size_t>(lenMbcs));
		CFIndex used = 0;
		CFStringGetBytes(converted, whole, cfEncodingForCodePage(cp), '?', false,
						 reinterpret_cast<UInt8 *>(static_cast<char *>(_multiByteStr)), needed, &used);
		_multiByteStr[static_cast<size_t>(lenMbcs)] = '\0';
	}
	else
		_multiByteStr.empty();

	CFRelease(converted);

	if (pLenMbcs)
		*pLenMbcs = lenMbcs;
	return _multiByteStr;
}

const char *WcharMbcsConvertor::wchar2char(const wchar_t *wcharStr2Convert, size_t codepage, intptr_t *mstart,
										   intptr_t *mend, int wcharLenIn, int *lenOut)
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

	wchar2char(wcharStr2Convert, codepage, wcharLenIn ? wcharLenIn : -1, nullptr);
	const int len = static_cast<int>(_multiByteStr.size());
	const intptr_t wcharLength = wcharLenIn ? static_cast<intptr_t>(wcharLenIn)
										   : static_cast<intptr_t>(std::wcslen(wcharStr2Convert));

	if (*mstart < wcharLength && *mend < wcharLength)
	{
		*mstart = multiByteLengthOfPrefix(wcharStr2Convert, static_cast<int>(*mstart), codepage);
		*mend = multiByteLengthOfPrefix(wcharStr2Convert, static_cast<int>(*mend), codepage);
		if (*mstart >= len || *mend > len)
		{
			*mstart = 0;
			*mend = 0;
		}
	}

	if (lenOut)
		*lenOut = len;
	return _multiByteStr;
}
