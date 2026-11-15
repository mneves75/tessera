// Implementation of the test-only entry points declared in include/NppEngineTesting.h.

#include "../include/NppEngineTesting.h"

#include <string.h>

#include <windows.h>

int NPETestItoa(int value, int radix, char *buffer, int bufferSize) {
	if (buffer == NULL || radix < 2 || radix > 36) {
		// _itoa's behaviour for an unsupported radix is undefined; fail instead of returning garbage.
		return -1;
	}
	char converted[40];
	memset(converted, 0, sizeof converted);
	_itoa(value, converted, radix);
	const int length = (int)strlen(converted);
	if (bufferSize <= length) {
		return -1;
	}
	memcpy(buffer, converted, (size_t)length + 1);
	return length;
}
