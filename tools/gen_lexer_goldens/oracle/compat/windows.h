/* Minimal <windows.h> for NppCore: the Windows types and macros Notepad++'s vendored encoding
 * files name, and the one Win32 call Utf8_16.cpp makes (IsTextUnicode), ported from Wine below.
 *
 * Nothing here imitates Win32 beyond those names, so the vendored logic stays untouched. Two
 * members need a real implementation: IsTextUnicode (compat/IsTextUnicode.cpp) and the byte-swap
 * and count-of intrinsics, which are macros with identical results.
 *
 * Notepad++ uses `_countof` (array length), `_byteswap_ushort` (UTF-16 byte order on write),
 * `UCHAR`/`DWORD`/`UINT`/`INT`/`BOOL` (sizes are fixed on Windows and fixed here), `NO_ERROR`
 * (0), and the IS_TEXT_UNICODE_* flags, whose values are Wine's include/winnt.h ones.
 */

#ifndef TESSERA_NPPCORE_COMPAT_WINDOWS_H
#define TESSERA_NPPCORE_COMPAT_WINDOWS_H

#include <stddef.h>
#include <stdint.h>
#include <assert.h>
#include <string.h>
#include <strings.h>

typedef unsigned char UCHAR;
typedef unsigned char BYTE;
typedef uint16_t WORD;
typedef uint32_t DWORD;
typedef unsigned int UINT;
typedef int INT;
/* No BOOL: Windows' BOOL is int, but Apple's Objective-C BOOL is bool in Objective-C++ and
 * redefining it here would clash with Foundation in the bridge. IsTextUnicode returns int, as
 * Win32's does (a non-zero test), so callers are unaffected. */
typedef void *HANDLE;
typedef intptr_t LONG_PTR;
typedef uintptr_t ULONG_PTR;
typedef uint32_t ULONG;
typedef uint64_t ULONGLONG;
/* Window-message parameter types, which ScintillaEditView::execute takes (ADR 0009): UINT_PTR,
 * LONG_PTR and LONG_PTR on Windows, pointer-sized here as there. */
typedef uintptr_t WPARAM;
typedef intptr_t LPARAM;
typedef intptr_t LRESULT;

#ifndef FALSE
#define FALSE 0
#endif
#ifndef TRUE
#define TRUE 1
#endif

#define NO_ERROR 0

/* Windows' ANSI path limit, named by NppConstants.h:343. */
#define MAX_PATH 260

#define INVALID_HANDLE_VALUE ((HANDLE)(intptr_t)-1)
#define GENERIC_READ 0x80000000u
#define GENERIC_WRITE 0x40000000u
#define FILE_SHARE_READ 0x00000001u
#define FILE_SHARE_WRITE 0x00000002u
#define FILE_ATTRIBUTE_NORMAL 0x00000080u
#define WM_USER 0x0400

#define RGB(r, g, b) ((DWORD)(((BYTE)(r) | ((WORD)((BYTE)(g)) << 8)) | (((DWORD)(BYTE)(b)) << 16)))
typedef DWORD COLORREF;

#define _countof(array) (sizeof(array) / sizeof((array)[0]))
#define _byteswap_ushort(value) (uint16_t)(((uint16_t)(value) >> 8) | ((uint16_t)(value) << 8))
/* MSVC's case-insensitive comparison is POSIX strcasecmp. EncodingMapper.cpp only includes
 * <string.h>, so the mapping is a compiler -D in Package.swift for the whole target, not a macro
 * here, where a second definition would clash. */

/* Code page conversion, the Win32 contract WcharMbcsConvertor relies on (ENC-CP-1).
 *
 * The tables behind these calls come from tools/codepages/sources through tools/gen-codepages.swift
 * (compat/codepages/CodePageTables.h); CoreFoundation is not involved.
 *
 * `wchar_t` is 32 bits on macOS but a wide character here is one UTF-16 **code unit** per element,
 * exactly what Windows' 16-bit wchar_t holds: a character above U+FFFF occupies two elements, a
 * surrogate pair. MultiByteToWideChar writes units, WideCharToMultiByte reads units.
 */
#define CP_ACP 0u
#define CP_UTF8 65001u
#define MB_ERR_INVALID_CHARS 0x00000008u
#define WC_ERR_INVALID_CHARS 0x00000080u

#define ERROR_INVALID_PARAMETER 87u
#define ERROR_INSUFFICIENT_BUFFER 122u
#define ERROR_NO_UNICODE_TRANSLATION 1113u
#define ERROR_INVALID_FLAGS 1004u

int MultiByteToWideChar(UINT CodePage, DWORD dwFlags, const char *lpMultiByteStr, int cbMultiByte,
						wchar_t *lpWideCharStr, int cchWideChar);
int WideCharToMultiByte(UINT CodePage, DWORD dwFlags, const wchar_t *lpWideCharStr, int cchWideChar,
						char *lpMultiByteStr, int cbMultiByte, const char *lpDefaultChar,
						int *lpUsedDefaultChar);
int IsDBCSLeadByteEx(UINT CodePage, BYTE TestChar);
DWORD GetLastError(void);
void SetLastError(DWORD dwErrCode);

/* IsTextUnicode's flags and its in/out parameter (winnt.h in Wine 10.0). */
#define IS_TEXT_UNICODE_ASCII16 0x0001
#define IS_TEXT_UNICODE_STATISTICS 0x0002
#define IS_TEXT_UNICODE_CONTROLS 0x0004
#define IS_TEXT_UNICODE_SIGNATURE 0x0008
#define IS_TEXT_UNICODE_UNICODE_MASK 0x000F
#define IS_TEXT_UNICODE_REVERSE_ASCII16 0x0010
#define IS_TEXT_UNICODE_REVERSE_STATISTICS 0x0020
#define IS_TEXT_UNICODE_REVERSE_CONTROLS 0x0040
#define IS_TEXT_UNICODE_REVERSE_SIGNATURE 0x0080
#define IS_TEXT_UNICODE_REVERSE_MASK 0x00F0
#define IS_TEXT_UNICODE_ILLEGAL_CHARS 0x0100
#define IS_TEXT_UNICODE_ODD_LENGTH 0x0200
#define IS_TEXT_UNICODE_DBCS_LEADBYTE 0x0400
#define IS_TEXT_UNICODE_NOT_UNICODE_MASK 0x0F00
#define IS_TEXT_UNICODE_NULL_BYTES 0x1000
#define IS_TEXT_UNICODE_NOT_ASCII_MASK 0xF000

/* Reads the buffer as 16-bit units in host order, as Win32 does on little-endian Windows.
 * Returns Win32's BOOL: zero for "not Unicode", non-zero otherwise. */
int IsTextUnicode(const void *buffer, INT size, INT *result);

#endif
