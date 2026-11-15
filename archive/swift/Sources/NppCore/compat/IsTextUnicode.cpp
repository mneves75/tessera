/* IsTextUnicode: a port of Wine's RtlIsTextUnicode, which is the Win32 behaviour Notepad++ relies
 * on when it guesses that a file without a BOM is UTF-16 little endian (Utf8_16.cpp:222-266).
 *
 * Source: Wine 10.0, dlls/ntdll/rtlstr.c, RtlIsTextUnicode (and the IS_TEXT_UNICODE_* values from
 * Wine 10.0 include/winnt.h). Wine is licensed LGPL-2.1-or-later, which GPL-3 code may link with
 * and reuse; the function body below keeps Wine's structure and comments so a future Wine change
 * maps line for line.
 *
 * Ported unchanged except for three C++/macOS adaptations:
 *  - the parameter type INT and the 16-bit WCHAR are the shim's, from compat/windows.h;
 *  - Wine's wcschr over a 16-bit literal string becomes containsUnit, because macOS wchar_t is
 *    32 bits and wcschr would compare 32-bit values against 16-bit code units;
 *  - nothing else: the tests applied, their order, the 256-unit window, the trailing-NUL quirk and
 *    the mask evaluation are Wine's, so on a little-endian host the result equals RtlIsTextUnicode.
 *
 * Only IS_TEXT_UNICODE_STATISTICS is exercised by Utf8_16.cpp; the other tests are kept so the
 * function is the one Win32 documents, not a narrower one.
 */

#include "windows.h"

namespace {

bool containsUnit(const uint16_t *set, uint16_t value) {
	for (const uint16_t *unit = set; *unit != 0; ++unit) {
		if (*unit == value) {
			return true;
		}
	}
	return false;
}

}  // namespace

int IsTextUnicode(const void *buffer, INT size, INT *flagsOut)
{
	const uint16_t *s = static_cast<const uint16_t *>(buffer);
	int i;
	unsigned int flags = ~0U;
	unsigned int out_flags = 0;

	if (size < (INT)sizeof(uint16_t))
	{
		/* FIXME: MSDN documents IS_TEXT_UNICODE_BUFFER_TOO_SMALL but there is no such thing... */
		if (flagsOut) *flagsOut = 0;
		return FALSE;
	}
	if (flagsOut)
		flags = static_cast<unsigned int>(*flagsOut);
	/*
	 * Apply various tests to the text string. According to the
	 * docs, each test "passed" sets the corresponding flag in
	 * the output flags. But some of the tests are mutually
	 * exclusive, so I don't see how you could pass all tests ...
	 */

	/* Check for an odd length ... pass if even. */
	if (size & 1) out_flags |= IS_TEXT_UNICODE_ODD_LENGTH;

	if (((const char *)buffer)[size - 1] == 0)
		size--;  /* Windows seems to do something like that to avoid e.g. false IS_TEXT_UNICODE_NULL_BYTES  */

	size /= static_cast<INT>(sizeof(uint16_t));
	/* Windows only checks the first 256 characters */
	if (size > 256) size = 256;

	/* Check for the special byte order unicode marks. */
	if (*s == 0xFEFF) out_flags |= IS_TEXT_UNICODE_SIGNATURE;
	if (*s == 0xFFFE) out_flags |= IS_TEXT_UNICODE_REVERSE_SIGNATURE;

	/* apply some statistical analysis */
	if (flags & IS_TEXT_UNICODE_STATISTICS)
	{
		int stats = 0;
		/* FIXME: checks only for ASCII characters in the unicode stream */
		for (i = 0; i < size; i++)
		{
			if (s[i] <= 255) stats++;
		}
		if (stats > size / 2)
			out_flags |= IS_TEXT_UNICODE_STATISTICS;
	}

	/* Check for unicode NULL chars */
	if (flags & IS_TEXT_UNICODE_NULL_BYTES)
	{
		for (i = 0; i < size; i++)
		{
			if (!(s[i] & 0xff) || !(s[i] >> 8))
			{
				out_flags |= IS_TEXT_UNICODE_NULL_BYTES;
				break;
			}
		}
	}

	if (flags & IS_TEXT_UNICODE_CONTROLS)
	{
		static const uint16_t controls[] = {'\r', '\n', '\t', ' ', 0x3000, 0};
		for (i = 0; i < size; i++)
		{
			if (containsUnit(controls, s[i]))
			{
				out_flags |= IS_TEXT_UNICODE_CONTROLS;
				break;
			}
		}
	}

	if (flags & IS_TEXT_UNICODE_REVERSE_CONTROLS)
	{
		static const uint16_t reverseControls[] = {0x0d00, 0x0a00, 0x0900, 0x2000, 0};
		for (i = 0; i < size; i++)
		{
			if (containsUnit(reverseControls, s[i]))
			{
				out_flags |= IS_TEXT_UNICODE_REVERSE_CONTROLS;
				break;
			}
		}
	}

	if (flagsOut)
	{
		out_flags &= static_cast<unsigned int>(*flagsOut);
		*flagsOut = static_cast<INT>(out_flags);
	}
	/* check for flags that indicate it's definitely not valid Unicode */
	if (out_flags & (IS_TEXT_UNICODE_REVERSE_MASK | IS_TEXT_UNICODE_NOT_UNICODE_MASK)) return FALSE;
	/* now check for invalid ASCII, and assume Unicode if so */
	if (out_flags & IS_TEXT_UNICODE_NOT_ASCII_MASK) return TRUE;
	/* now check for Unicode flags */
	if (out_flags & IS_TEXT_UNICODE_UNICODE_MASK) return TRUE;
	/* no flags set */
	return FALSE;
}
