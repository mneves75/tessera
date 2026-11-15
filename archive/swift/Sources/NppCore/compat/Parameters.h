/* Minimal Parameters.h for NppCore.
 *
 * Utf8_16.h includes "Parameters.h" only for the UniMode enum, which Notepad++ v8.9.9 keeps in
 * MISC/Common/NppConstants.h (line 178). That header is vendored, so this shim is an include
 * forwarder, not a reimplementation: no definition is copied, and NppConstants.h stays the single
 * source of UniMode and EolType.
 */

#ifndef TESSERA_NPPCORE_COMPAT_PARAMETERS_H
#define TESSERA_NPPCORE_COMPAT_PARAMETERS_H

#include "NppConstants.h"

#endif
