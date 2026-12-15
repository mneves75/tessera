/* Minimal <windows.h> shim for upstream lexers/LexUser.cxx on macOS and Linux.
 *
 * LexUser.cxx needs _itoa for nestingBuffer and declarations for strlen and strcmp.
 * Keep the shim usable from Tessera's C test entry point.
 */

#ifndef TESSERA_COMPAT_WINDOWS_H
#define TESSERA_COMPAT_WINDOWS_H

#include <string.h>

/* MSVC's _itoa, reproduced exactly:
 *   - radix 2..36, lowercase digits above 9;
 *   - radix 10 with a negative value writes a leading '-';
 *   - any other radix converts the value's two's-complement bits, so -5 in radix 16 is "fffffffb";
 *   - INT_MIN is safe, because the magnitude is negated in unsigned arithmetic;
 *   - the caller sizes the buffer: exactly the digits plus a terminator are written, as MSVC does.
 * The value of radix outside 2..36 is undefined in MSVC; here it writes nothing and returns buffer.
 */
static char *_itoa(int value, char *buffer, int radix) {
	static const char digits[] = "0123456789abcdefghijklmnopqrstuvwxyz";
	char temporary[36];
	char *write = temporary + sizeof temporary;
	char *start = buffer;
	unsigned int magnitude;

	if (radix < 2 || radix > 36) {
		return buffer;
	}

	*--write = '\0';
	magnitude = (unsigned int)value;
	if (radix == 10 && value < 0) {
		magnitude = 0u - magnitude;
	}
	do {
		*--write = digits[magnitude % (unsigned int)radix];
		magnitude /= (unsigned int)radix;
	} while (magnitude != 0u);
	if (radix == 10 && value < 0) {
		*--write = '-';
	}

	while ((*start++ = *write++) != '\0') {
	}
	return buffer;
}

#endif
