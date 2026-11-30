/* The Win32 code page calls Tessera's WcharMbcsConvertor needs, over the generated tables.
 *
 * Windows' MultiByteToWideChar and WideCharToMultiByte are what Notepad++ converts with
 * (docs/spec/05-encodings.md, ENC-CP-1), and the copied upstream bodies in Common.cpp call them
 * with flags 0 and, to find a character cut at the end of a chunk, MB_ERR_INVALID_CHARS. Everything
 * here follows that contract; the tables come from tools/codepages/sources (see CodePageTables.h).
 *
 * `wchar_t` is 32 bits on macOS and holds one UTF-16 code unit per element, like Windows' 16-bit
 * wchar_t: a supplementary character is two elements. Nothing in this file assumes otherwise.
 *
 * Assumptions recorded for the oracle (ENC-CP-1 says every row stays unverified until the reference
 * dump matches):
 *  - CP_UTF8 behaves as Windows Vista and later does. With flags 0 an invalid UTF-8 byte becomes one
 *    U+FFFD and is consumed on its own, so a broken sequence of n bytes yields n replacements — the
 *    reading the ENC-EX-1 tests see. The other reading of Windows ("one U+FFFD per maximal invalid
 *    subpart") is not implemented; the oracle decides which is right. MB_ERR_INVALID_CHARS fails
 *    instead of replacing, and a lone surrogate converts to EF BF BD.
 *  - A surrogate pair is one character to WideCharToMultiByte, so a code page without the character
 *    gets one default byte, not two.
 *  - CP_ACP (0) means 65001, because Tessera runs Notepad++'s UTF-8 system code page mode
 *    (ADR 0006).
 */

#include "windows.h"

#include "codepages/CodePageTables.h"

#include <cstring>
#include <vector>

namespace {

thread_local DWORD g_lastError = NO_ERROR;

constexpr UINT kUtf8 = CP_UTF8;

UINT resolvedCodePage(UINT codePage)
{
	return codePage == CP_ACP ? kUtf8 : codePage;
}

bool isSurrogateHigh(uint16_t unit)
{
	return unit >= 0xD800 && unit <= 0xDBFF;
}

bool isSurrogateLow(uint16_t unit)
{
	return unit >= 0xDC00 && unit <= 0xDFFF;
}

struct Decoded {
	uint16_t units[2];
	int unitCount;    // 1, or 2 for a surrogate pair
	int bytesConsumed;  // 0 when the sequence is invalid
};

/// One UTF-8 character, or bytesConsumed == 0 when the bytes at `input` do not start a valid one.
Decoded decodeUtf8(const unsigned char *input, size_t available)
{
	const unsigned char lead = input[0];
	Decoded decoded{{0, 0}, 0, 0};
	if (lead < 0x80)
	{
		decoded.units[0] = lead;
		decoded.unitCount = 1;
		decoded.bytesConsumed = 1;
		return decoded;
	}

	int length = 0;
	uint32_t code = 0;
	uint32_t lowest = 0;
	if ((lead & 0xE0) == 0xC0)
	{
		length = 2;
		code = lead & 0x1F;
		lowest = 0x80;
	}
	else if ((lead & 0xF0) == 0xE0)
	{
		length = 3;
		code = lead & 0x0F;
		lowest = 0x800;
	}
	else if ((lead & 0xF8) == 0xF0)
	{
		length = 4;
		code = lead & 0x07;
		lowest = 0x10000;
	}
	else
	{
		return decoded;
	}

	if (available < static_cast<size_t>(length))
		return decoded;  // truncated
	for (int i = 1; i < length; ++i)
	{
		const unsigned char continuation = input[i];
		if ((continuation & 0xC0) != 0x80)
			return decoded;
		code = (code << 6) | (continuation & 0x3F);
	}
	if (code < lowest || code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF))
		return decoded;  // overlong, out of range, or a surrogate

	if (code < 0x10000)
	{
		decoded.units[0] = static_cast<uint16_t>(code);
		decoded.unitCount = 1;
	}
	else
	{
		const uint32_t supplementary = code - 0x10000;
		decoded.units[0] = static_cast<uint16_t>(0xD800 + (supplementary >> 10));
		decoded.units[1] = static_cast<uint16_t>(0xDC00 + (supplementary & 0x3FF));
		decoded.unitCount = 2;
	}
	decoded.bytesConsumed = length;
	return decoded;
}

void appendUtf8(uint32_t code, std::vector<char> &out)
{
	if (code < 0x80)
	{
		out.push_back(static_cast<char>(code));
	}
	else if (code < 0x800)
	{
		out.push_back(static_cast<char>(0xC0 | (code >> 6)));
		out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
	}
	else if (code < 0x10000)
	{
		out.push_back(static_cast<char>(0xE0 | (code >> 12)));
		out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3F)));
		out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
	}
	else
	{
		out.push_back(static_cast<char>(0xF0 | (code >> 18)));
		out.push_back(static_cast<char>(0x80 | ((code >> 12) & 0x3F)));
		out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3F)));
		out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
	}
}

/// The replacement Windows writes for a lone surrogate in UTF-8: U+FFFD's own bytes.
void appendReplacementUtf8(std::vector<char> &out)
{
	appendUtf8(0xFFFD, out);
}

const tessera::codepages::WcMapping *findWideMapping(const tessera::codepages::CodePageTable *table,
													 uint16_t unit)
{
	size_t low = 0;
	size_t high = table->wcCount;
	while (low < high)
	{
		const size_t middle = low + (high - low) / 2;
		if (table->wc[middle].unit == unit)
			return &table->wc[middle];
		if (table->wc[middle].unit < unit)
			low = middle + 1;
		else
			high = middle;
	}
	return nullptr;
}

size_t unitCount(const wchar_t *text, int length)
{
	if (length >= 0)
		return static_cast<size_t>(length);
	size_t count = 0;
	while (text[count] != 0)
		++count;
	return count + 1;  // a NUL-terminated input includes its terminator in the count
}

}  // namespace

DWORD GetLastError(void)
{
	return g_lastError;
}

void SetLastError(DWORD dwErrCode)
{
	g_lastError = dwErrCode;
}

int IsDBCSLeadByteEx(UINT codePage, BYTE testChar)
{
	const tessera::codepages::CodePageTable *table =
		tessera::codepages::find(resolvedCodePage(codePage));
	if (!table)
		return 0;
	return table->leadBytes[testChar] != 0;
}

int MultiByteToWideChar(UINT codePage, DWORD flags, const char *multiByte, int multiByteLength,
						wchar_t *wideChar, int wideCharCapacity)
{
	if ((flags & ~static_cast<DWORD>(MB_ERR_INVALID_CHARS)) != 0)
	{
		SetLastError(ERROR_INVALID_FLAGS);
		return 0;
	}
	const bool strict = (flags & MB_ERR_INVALID_CHARS) != 0;

	if (!multiByte)
	{
		SetLastError(ERROR_INVALID_PARAMETER);
		return 0;
	}
	if (multiByteLength == 0)
		return 0;

	const UINT cp = resolvedCodePage(codePage);
	const size_t count =
		multiByteLength < 0 ? std::strlen(multiByte) + 1 : static_cast<size_t>(multiByteLength);
	std::vector<uint16_t> units;
	units.reserve(count);

	if (cp == kUtf8)
	{
		size_t index = 0;
		while (index < count)
		{
			const Decoded decoded =
				decodeUtf8(reinterpret_cast<const unsigned char *>(multiByte) + index, count - index);
			if (decoded.bytesConsumed == 0)
			{
				if (strict)
				{
					SetLastError(ERROR_NO_UNICODE_TRANSLATION);
					return 0;
				}
				units.push_back(0xFFFD);
				++index;
				continue;
			}
			units.push_back(decoded.units[0]);
			if (decoded.unitCount == 2)
				units.push_back(decoded.units[1]);
			index += static_cast<size_t>(decoded.bytesConsumed);
		}
	}
	else
	{
		const tessera::codepages::CodePageTable *table = tessera::codepages::find(cp);
		if (!table)
		{
			SetLastError(ERROR_INVALID_PARAMETER);
			return 0;
		}

		const unsigned char *input = reinterpret_cast<const unsigned char *>(multiByte);
		size_t index = 0;
		while (index < count)
		{
			const unsigned char byte = input[index];
			if (table->leadBytes[byte] && index + 1 < count)
			{
				const uint16_t mapped = table->dbcs[(static_cast<size_t>(byte) << 8) | input[index + 1]];
				if (mapped != 0)
				{
					units.push_back(mapped);
					index += 2;
					continue;
				}
			}
			if (!table->leadBytes[byte] && (table->mbAssigned[byte / 8] & (1u << (byte % 8))) != 0)
			{
				units.push_back(table->mb[byte]);
				index += 1;
				continue;
			}
			// A lead byte with an invalid trail, a lead byte at the very end, or an unassigned byte:
			// one default unit for this byte, and the next byte is converted on its own.
			if (strict)
			{
				SetLastError(ERROR_NO_UNICODE_TRANSLATION);
				return 0;
			}
			units.push_back(table->wcDefault);
			index += 1;
		}
	}

	if (wideCharCapacity == 0)
		return static_cast<int>(units.size());
	if (!wideChar)
	{
		SetLastError(ERROR_INVALID_PARAMETER);
		return 0;
	}
	if (static_cast<size_t>(wideCharCapacity) < units.size())
	{
		SetLastError(ERROR_INSUFFICIENT_BUFFER);
		return 0;
	}
	for (size_t index = 0; index < units.size(); ++index)
		wideChar[index] = static_cast<wchar_t>(units[index]);
	return static_cast<int>(units.size());
}

int WideCharToMultiByte(UINT codePage, DWORD flags, const wchar_t *wideChar, int wideCharLength,
						char *multiByte, int multiByteCapacity, const char *defaultChar,
						int *usedDefaultChar)
{
	if ((flags & ~static_cast<DWORD>(WC_ERR_INVALID_CHARS)) != 0)
	{
		SetLastError(ERROR_INVALID_FLAGS);
		return 0;
	}
	const UINT cp = resolvedCodePage(codePage);
	if (flags != 0 && cp != kUtf8)
	{
		SetLastError(ERROR_INVALID_FLAGS);
		return 0;
	}
	const bool strict = (flags & WC_ERR_INVALID_CHARS) != 0;

	if (!wideChar)
	{
		SetLastError(ERROR_INVALID_PARAMETER);
		return 0;
	}
	if (wideCharLength == 0)
		return 0;

	const size_t count = unitCount(wideChar, wideCharLength);
	std::vector<char> bytes;
	bytes.reserve(count);
	bool usedDefault = false;

	const tessera::codepages::CodePageTable *table =
		cp == kUtf8 ? nullptr : tessera::codepages::find(cp);
	if (cp != kUtf8 && !table)
	{
		SetLastError(ERROR_INVALID_PARAMETER);
		return 0;
	}

	size_t index = 0;
	while (index < count)
	{
		const uint32_t unit = static_cast<uint32_t>(wideChar[index]);
		const bool pair =
			isSurrogateHigh(static_cast<uint16_t>(unit)) && index + 1 < count &&
			isSurrogateLow(static_cast<uint16_t>(wideChar[index + 1]));

		if (cp == kUtf8)
		{
			if (pair)
			{
				const uint32_t supplementary =
					0x10000 + ((unit - 0xD800) << 10) + (static_cast<uint32_t>(wideChar[index + 1]) - 0xDC00);
				appendUtf8(supplementary, bytes);
				index += 2;
				continue;
			}
			if (isSurrogateHigh(static_cast<uint16_t>(unit)) || isSurrogateLow(static_cast<uint16_t>(unit)))
			{
				if (strict)
				{
					SetLastError(ERROR_NO_UNICODE_TRANSLATION);
					return 0;
				}
				appendReplacementUtf8(bytes);
				index += 1;
				continue;
			}
			appendUtf8(unit, bytes);
			index += 1;
			continue;
		}

		if (pair || isSurrogateHigh(static_cast<uint16_t>(unit)) ||
			isSurrogateLow(static_cast<uint16_t>(unit)))
		{
			// One character the code page cannot represent: one default byte, as Windows writes for a
			// character outside the code page (the surrogate-pair part is an assumption, marked above).
			bytes.push_back(static_cast<char>(defaultChar ? static_cast<unsigned char>(*defaultChar)
														  : table->mbDefault));
			usedDefault = true;
			index += pair ? 2 : 1;
			continue;
		}

		const tessera::codepages::WcMapping *mapping = findWideMapping(table, static_cast<uint16_t>(unit));
		if (mapping)
		{
			if ((mapping->value & 0xFF00) != 0)
			{
				bytes.push_back(static_cast<char>(mapping->value >> 8));
				bytes.push_back(static_cast<char>(mapping->value & 0xFF));
			}
			else
			{
				bytes.push_back(static_cast<char>(mapping->value & 0xFF));
			}
			index += 1;
			continue;
		}

		bytes.push_back(static_cast<char>(defaultChar ? static_cast<unsigned char>(*defaultChar)
													  : table->mbDefault));
		usedDefault = true;
		index += 1;
	}

	if (usedDefaultChar)
		*usedDefaultChar = usedDefault ? 1 : 0;

	if (multiByteCapacity == 0)
		return static_cast<int>(bytes.size());
	if (!multiByte)
	{
		SetLastError(ERROR_INVALID_PARAMETER);
		return 0;
	}
	if (static_cast<size_t>(multiByteCapacity) < bytes.size())
	{
		SetLastError(ERROR_INSUFFICIENT_BUFFER);
		return 0;
	}
	std::memcpy(multiByte, bytes.data(), bytes.size());
	return static_cast<int>(bytes.size());
}
