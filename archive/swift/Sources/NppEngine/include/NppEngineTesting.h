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

/* Makes the next document load fail the way an append can: the failure is injected into the engine
 * itself (SCI_SETSTATUS), the bytes are not appended, and the document is left cleared — the
 * truncated document a load must never report as a success. Used only to prove that the load path
 * reads the engine's status (SCI_GETSTATUS) instead of assuming the result.
 *
 * Declared only in a debug build: the flag, its setter and its check compile out of a release build
 * (#if DEBUG in bridge/NPEEditorView.mm), so the shipping product carries no test hook. */
#if DEBUG
void NPETestRefuseNextDocumentLoad(void);
#endif

#ifdef __cplusplus
}
#endif

#endif
