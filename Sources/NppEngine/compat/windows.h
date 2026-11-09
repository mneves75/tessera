// Minimal <windows.h> shim so pristine upstream lexers/LexUser.cxx compiles on macOS.
// LexUser.cxx includes <windows.h> only for _itoa (see the nestingBuffer block); this
// header provides exactly that and nothing else. It never imitates Win32 behaviour
// beyond the one call, so lexer logic stays untouched.

#ifndef TESSERA_COMPAT_WINDOWS_H
#define TESSERA_COMPAT_WINDOWS_H

#include <stdio.h>

// MSVC's _itoa(value, buffer, radix): writes the digits plus a terminating NUL.
// LexUser.cxx calls it with radix 10 only, into a buffer it sizes for two digits.
static inline char *_itoa(int value, char *buffer, int radix) {
	if (radix == 10) {
		snprintf(buffer, 3, "%d", value);
	} else {
		static const char digits[] = "0123456789abcdefghijklmnopqrstuvwxyz";
		char tmp[36];
		int n = 0;
		unsigned int magnitude = static_cast<unsigned int>(value < 0 ? -value : value);
		do {
			tmp[n++] = digits[magnitude % static_cast<unsigned int>(radix)];
			magnitude /= static_cast<unsigned int>(radix);
		} while (magnitude != 0 && n < static_cast<int>(sizeof tmp));
		int i = 0;
		if (value < 0) {
			buffer[i++] = '-';
		}
		while (n > 0) {
			buffer[i++] = tmp[--n];
		}
		buffer[i] = '\0';
	}
	return buffer;
}

#endif
