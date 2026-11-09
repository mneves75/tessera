/* Test-only entry points into NppEngine internals that Swift cannot reach otherwise.
 *
 * This header is public only so the test target can call it; nothing in the app uses it.
 */

#ifndef NPPENGINE_TESTING_H
#define NPPENGINE_TESTING_H

#ifdef __cplusplus
extern "C" {
#endif

/* Runs compat/windows.h's _itoa (the shim pristine LexUser.cxx uses) into a bounded buffer.
 * Returns the number of bytes written excluding the terminator, or -1 when the conversion does not
 * fit, in which case nothing is written. */
int NPETestItoa(int value, int radix, char *buffer, int bufferSize);

#ifdef __cplusplus
}
#endif

#endif
